---
id: product-demo-video
title: Como fazer um vídeo de demonstração de produto
sidebar_label: Vídeo de demonstração
description: "Grave uma demonstração, guie o público com zooms e mudanças de layout, edite a narração, adicione legendas e exporte o vídeo."
keywords:
  - vídeo de demonstração de produto
  - como gravar demo de software
  - vídeo demo com zoom e legendas
  - tutorial de gravação de tela
  - teleprompter
---

# Como fazer um vídeo de demonstração de produto

Vamos usar um aplicativo de fotos. Mostre como importar uma imagem, escolher uma cor e compartilhar a paleta. Adapte os três passos ao seu produto.

[Demonstração com agente](../guides/agent-demo.md)

## Antes de começar {#before-you-start}

- Instale o OpenScreen pela [página de download](/download/). A [Instalação](../installation.md) cobre cada plataforma.
- Decida onde o vídeo será assistido. Isso define o formato: 16:9 para um site ou uma página de documentação, 9:16 para um feed vertical, 1:1 para um espaço quadrado.
- Prepare o produto: uma conta de demonstração, dados de exemplo, notificações desativadas.

## 1. Escreva o roteiro na janela de notas {#1-write-the-script-in-the-notes-window}

Abra **Notas** na barra de gravação. Escreva uma ação por linha e dê tempo para o público ver o resultado de cada clique.

## 2. Grave a tela ou uma janela {#2-record-the-screen-or-a-window}

Escolha uma janela para mostrar um aplicativo ou uma tela para alternar entre aplicativos. No macOS, use o seletor do sistema quando aparecer. No Wayland, clique em Gravar e escolha o que compartilhar na caixa de diálogo do sistema.

Ative o microfone e confira o medidor de nível. Ative o áudio do sistema se o produto emitir som, e a webcam se você quiser aparecer na tela.

Os primeiros 2,5 segundos ficam em plano aberto. Aguarde esse tempo antes do primeiro clique e faça uma pausa para mostrar o resultado.

Clique em **Gravar**. Se a contagem regressiva de três segundos estiver ativada, espere o cronômetro começar antes de falar.

Faça um teste curto. Ouça sua voz, confira o enquadramento da câmera e verifique se nenhuma nota ou notificação particular aparece.

[Gravação](../recording.md)

## 3. Escolha o layout da webcam e o fundo {#3-choose-the-webcam-layout-and-background}

Confira se o clipe tem uma faixa de câmera ou [adicione um avatar](../voice-and-avatar.md) antes de escolher um layout com câmera.

Pressione `C` no ponto desejado e escolha o layout do trecho. Mostre a tela e a câmera lado a lado, sobreponha a câmera ao vídeo ou exiba só a câmera ou a tela. Arraste as bordas para ajustar a duração.

Use um quadro horizontal para um site e vertical para o celular. Um fundo estático ajuda a acompanhar o cursor.

## 4. Adicione zooms automáticos {#4-add-automatic-zooms}

Ative o zoom automático nos cliques antes de gravar. Se faltar um clique, pressione `Z` no momento certo e posicione o foco manualmente.

Depois, revise os zooms. Clique em um zoom para definir o nível (uma predefinição de 1.5× a 3.5×, ou qualquer nível até 5× digitado), o modo de foco (Automático segue o cursor, Manual mantém um ponto fixo) e uma câmera 3D opcional. Pressione `Z` para adicionar um zoom manualmente e `Ctrl/Cmd+D` para excluir um que você não quiser.

## 5. Corte pela transcrição e acelere o tempo morto {#5-cut-from-the-transcript-and-speed-up-dead-time}

Abra **Transcrição** com o clipe na linha do tempo. Se faltar texto, inicie a transcrição e deixe o Whisper baixar um modelo se necessário. Depois disso, é possível transcrever offline.

- **Corrigir uma legenda.** Substitua a palavra incorreta. Em um clipe gravado, digitar ou pressionar `Backspace` altera o roteiro e mantém a gravação. Para mudar o que se ouve, [revise a geração de voz](../voice-and-avatar.md).
- **Remover uma frase do vídeo.** Selecione a frase e escolha **Cut video**. A reprodução pula o trecho riscado. Use o controle de restauração do corte para recuperá-lo.
- **Adicionar uma frase sem sobrescrever a seguinte.** Clique com o botão direito na posição desejada, escolha **Insert clip** e digite. A imagem fica congelada enquanto a frase é falada e os clipes seguintes se deslocam.

[Edição da transcrição](../captions.md#transcript-editing)

Selecione uma região de velocidade e ajuste a reprodução. Experimente 2× para uma espera longa ou 0,5× para um gesto rápido. Confira as duas transições.

**Junte várias tomadas.** Mude para **Mídia**, use **Importar mídia** se uma tomada ainda não estiver na lista e arraste o cartão dela para a fileira de clipes. Ele entra no fim da linha do tempo, e você o arrasta para o lugar certo. Veja [Biblioteca de mídia](../media-library.md).

## 6. Desfoque dados privados, faça anotações, adicione som {#6-blur-private-data-annotate-add-sound}

Pressione `A` para adicionar uma anotação e escolha o **Tipo** dela:

- **Desfoque**: Gaussiano ou Mosaico, retângulo ou oval. Coloque-o sobre e-mails, chaves de API ou nomes de clientes, estenda a região por todos os quadros em que eles aparecem e depois percorra o vídeo para conferir.
- **Texto**: com uma animação opcional (Esmaecer, Subir, Aparecer, Deslizar à Esquerda, Máquina de Escrever ou Pulsar).
- **Seta**: oito direções, largura do traço e cor ajustáveis.
- **Imagem**: um JPG, PNG, GIF ou WebP, como um logo.

Pressione `M` para abrir o menu de áudio e adicionar uma faixa. Ajuste o volume da música enquanto ouve a narração para manter a fala clara.

A aba **Cursor** muda o estilo do ponteiro gravado no passo 2. Todas as ferramentas estão listadas em [Edição e linha do tempo](../editing-timeline.md).

## 7. Embuta as legendas {#7-burn-in-captions}

Na aba **Transcrição**, clique em **Legendas** e ative **Mostrar legendas**. Elas são desenhadas ao vivo a partir da transcrição, então os cortes do passo 5 valem para elas sem nenhuma etapa extra. Defina a fonte, o tamanho, o negrito, a cor, a caixa de fundo, a posição e de 1 a 12 palavras por linha. Confira o posicionamento na pré-visualização depois de qualquer mudança de formato.

Para que o público possa ativar e desativar as legendas, escolha **Exportar SRT** ou **Exportar VTT** nos ajustes de legenda. Oculte as legendas antes de exportar o vídeo para evitar texto duplicado. Um agente pode gerar os mesmos arquivos com `exportCaptions`.

## 8. Exporte {#8-export}

Comece em 1080p para uma demonstração. Confira as dimensões após recortar ou mudar o layout. Escolha **Origem** para calcular a resolução a partir dos clipes.

**Exporte.** Clique em **Exportar** na barra superior:

- **MP4** — qualidade **Baixa** (720p), **Média** (1080p) ou **Alta** (resolução de origem); taxa de quadros de 24 / 30 / 60 fps; codec **H.264**.
- **GIF** — taxa de quadros de 15 / 20 / 25 / 30 fps, tamanho Small / Medium / Large / Original e a opção **Repetir GIF**.

Não há marca d'água. Para exportar em outro formato, mude o formato e exporte de novo.

Confira o enquadramento, a última legenda e as transições entre voz gravada e gerada no arquivo exportado. Para automatizar a exportação, use a [linha de comando](../cli.md#native-cli).

Guarde o arquivo `.openscreen` junto com as mídias originais. O projeto é salvo automaticamente. Exporte uma cópia para compartilhar.

## Publique o arquivo {#publish-the-file}

O OpenScreen não hospeda o seu vídeo, não cria links de compartilhamento nem conta visualizações. Envie o arquivo exportado para onde o seu público vai assistir.
