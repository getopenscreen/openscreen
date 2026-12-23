---
id: recording
title: Gravação de tela
sidebar_position: 4
sidebar_label: Gravação
description: "Grave uma janela ou a tela inteira com o HUD do OpenScreen: áudio do sistema, microfone, webcam, modos de cursor, contagem regressiva e captura nativa."
keywords:
  - gravar tela
  - captura de janela
  - gravação de áudio do sistema
  - gravação de webcam
  - ScreenCaptureKit
  - Windows Graphics Capture
  - PipeWire
---

# Gravação de tela

Escolha uma janela ou uma tela. Ative o microfone para narrar e o áudio do sistema para que o público ouça o aplicativo. A webcam é opcional. Faça uma gravação curta, pare e reproduza o trecho no editor.

## Como escolher uma fonte {#choosing-a-source}

Escolha uma janela para mostrar um aplicativo ou uma tela para alternar entre aplicativos. No macOS, use o seletor do sistema quando aparecer. No Wayland, clique em Gravar e escolha o que compartilhar na caixa de diálogo do sistema.

Não há captura de região: você grava uma tela inteira ou uma janela e corta a imagem depois, clipe por clipe, no editor.

## Áudio {#audio}

- **Áudio do sistema** — captura o que está tocando no computador. Fica desativado quando a gravação começa.
- **Microfone** — grava a sua voz. **Configurações de dispositivos** (a engrenagem) escolhe o dispositivo de entrada e mostra um medidor de nível ao vivo, para você confirmar o microfone certo antes de começar.
- **Webcam** — grava você como faixa própria, composta depois no editor. **Configurações de dispositivos** escolhe a câmera e a qualidade dela, com uma pré-visualização.

O suporte a áudio do sistema depende do seu sistema operacional — veja as [diferenças entre plataformas](./installation.md#platform-differences).

Em gravações com faixas separadas, o Whisper transcreve apenas o microfone. O áudio do sistema e a música adicionada não geram texto. Em um vídeo importado, confira o áudio do arquivo original. Ao mover uma gravação, mantenha `-voice.wav` e `-system.wav` junto ao vídeo.

[Legendas e transcrição](./captions.md) · [Voz e avatar](./voice-and-avatar.md)

## Modo do cursor {#cursor-mode}

No Windows, no macOS e no Linux, um botão de modo do cursor alterna entre:
- **Sobreposição editável** (padrão) — o cursor do sistema não entra na imagem gravada, e o movimento dele é gravado como dados, para que o OpenScreen desenhe um cursor que você pode personalizar com temas, redimensionar e animar no editor.
- **Sistema** — grava o cursor do sistema como ele é, sem edição.

O que a sobreposição editável captura depende da plataforma:
- **Windows** — o formato real do cursor e os cliques.
- **macOS** — o formato do cursor e os cliques, que exigem a permissão de Acessibilidade. Nesse modo, apertar gravar sem ela abre a janela de permissões, em vez de começar a gravar (veja a [instalação no macOS](./installation.md#macos)).
- **Linux** — posição e formato pelo portal ScreenCast, além dos cliques com o botão esquerdo quando seu usuário tem acesso de leitura ao mouse, por uma regra do udev (recomendada) ou pelo grupo `input` (veja [Cliques do mouse no Wayland](./installation.md#mouse-clicks-on-wayland)).

## Controles de gravação {#recording-controls}

- **Gravar / Parar** — fora da gravação, a dica dele diz *Iniciar gravação* (*Por favor, selecione uma fonte para gravar* se nenhuma fonte foi escolhida) e, durante a gravação, aparece um cronômetro `mm:ss` ao vivo (ele fica âmbar quando a gravação está pausada).
- **Pausar / Retomar** — disponível durante a gravação.
- **Reiniciar** — descarta a tomada atual e começa do zero.
- **Cancelar** — descarta a tomada atual sem salvar.
- **Abrir Studio** — muda para o editor (oculto durante a gravação).

## Contagem regressiva {#countdown}

Clique em **Gravar**. Se a contagem regressiva de três segundos estiver ativada, espere o cronômetro começar antes de falar.

Ative o zoom automático nos cliques antes de gravar. Se faltar um clique, pressione `Z` no momento certo e posicione o foco manualmente.

## Outros controles do HUD {#other-hud-controls}

- **Configurações de dispositivos** (a engrenagem) — o microfone e a câmera selecionados, sem sair do HUD.
- **Notas** — abre uma pequena janela de rascunho com texto formatado, útil para um roteiro ou uma lista de deixas enquanto você grava. Ela é salva localmente entre sessões. A janela fica por cima quando o ambiente de trabalho permite. No Wayland nativo, as notas podem ficar atrás de outras janelas porque o protocolo padrão não permite que janelas comuns solicitem ficar por cima. Alguns ambientes de trabalho oferecem uma opção própria, como “Manter acima das outras” no KDE. No macOS, as notas não aparecem sobre o espaço de tela cheia de outro aplicativo.
- Controles de janela para ocultar o HUD ou fechar o app.

## Gravar pelo editor (modo Gravar) {#recording-from-the-editor-rec-mode}

Você não precisa começar pelo HUD. No editor, mude a barra superior para **Gravar** para ter uma página de preparação em tamanho completo, em vez de uma cápsula:

- **Áudio do sistema**, **Microfone**, **Câmera** — cada um é uma linha de ativar/desativar; o microfone e a câmera se expandem em uma lista de dispositivos, e a câmera mostra uma pré-visualização ao vivo para você se enquadrar antes de começar.
- **Cursor editável** — ativado significa o cursor da sobreposição editável; desativado significa o cursor comum do sistema.

Faça um teste curto. Ouça sua voz, confira o enquadramento da câmera e verifique se nenhuma nota ou notificação particular aparece.

Depois de parar a gravação, vá para [Edição e linha do tempo](./editing-timeline.md) para dar forma a ela — ou para a [Biblioteca de mídia](./media-library.md), se estiver juntando várias tomadas.
