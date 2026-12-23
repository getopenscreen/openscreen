---
id: media-library
title: Biblioteca de mídia e clipes
sidebar_position: 5
description: "Gerencie fontes e clipes no OpenScreen: importe vídeos, recorte, corte a imagem e reordene clipes na linha do tempo e defina o tamanho de saída."
keywords:
  - biblioteca de mídia
  - clipes de vídeo
  - cortar vídeo
  - recortar vídeo
  - linha do tempo
---

# Biblioteca de mídia e clipes

Adicione suas gravações em **Mídia** e escolha na linha do tempo os trechos que deseja manter.

## Modo Mídia {#media-mode}

Importe um vídeo em **Mídia**. Se ele ainda não estiver na linha do tempo, arraste-o para a faixa de clipes. Use `M` para áudio e [anotações de imagem](./editing-timeline.md#annotations) para um logotipo.

[Transcrição](./captions.md#transcribing)

## Clipes na linha do tempo {#clips-on-the-timeline}

A fileira de baixo da linha do tempo é a faixa de clipes. Cada clipe mostra a própria forma de onda.

**Como ler a forma de onda.** Quando as duas curvas aparecem, a de cima representa a voz gravada ou gerada e a de baixo, o áudio do sistema e as faixas adicionadas. Os pontos indicam texto que ainda precisa de voz. Ao arrastar um clipe inserido, o texto, a voz e a imagem se movem juntos.

- **Arraste para reordenar.** As regiões acima acompanham o clipe delas — um zoom que você colocou em um clipe continua nesse clipe quando ele é movido.
- **Clique duplo** (ou o lápis em um clipe) abre **Editar clipe**: pontos de entrada/saída com um intervalo que pode ser percorrido, e um retângulo de corte com alças arrastáveis, campos numéricos X/Y/L/A e proporções predefinidas. O corte da imagem é por clipe.
- **Excluir clipe** remove o clipe da linha do tempo; a fonte continua na biblioteca de mídia.
- **Solte uma fonte de vídeo na fileira de clipes** para adicioná-la ao fim da linha do tempo e depois arraste-a para o lugar certo.

Os clipes são sempre contíguos — sem lacunas, sem sobreposições. Remover ou reordenar um clipe fecha o espaço que ele deixaria na régua.

## Tamanho de saída {#output-size}

O controle **Formato** na aba **Composição** define a proporção do quadro; **Original** lista as proporções reais dos clipes do projeto. Cada clipe é encaixado nesse quadro, então misturar uma gravação de tela 16:9 com uma captura de celular 9:16 na mesma linha do tempo funciona — a resolução gerada está em [Exportação](./export.md#resolution). **Auto** só é oferecido enquanto todos os clipes têm a mesma proporção e o mesmo layout de câmera: aí ele molda o quadro em volta deles, com o espaçamento.

## Como começar um projeto {#starting-a-project}

**Novo projeto** pede um nome e um ponto de partida:

- **Gravação de tela** — vai direto para o [modo Gravar](./recording.md#recording-from-the-editor-rec-mode).
- **Importar mídia** — abre o seletor de arquivos.

Guarde o arquivo `.openscreen` junto com as mídias originais. O projeto é salvo automaticamente. Exporte uma cópia para compartilhar.

## Gerenciar gravações {#managing-recordings}

Ao excluir um projeto, você também pode enviar as gravações dele para a lixeira. Só aparecem as gravações do OpenScreen que nenhum outro projeto usa. Os vídeos importados ficam onde estão.

**Gerenciar gravações**, no menu do OpenScreen, lista todas as tomadas da sua pasta de gravações, da mais recente para a mais antiga, com o tamanho e os projetos que as usam. Marque as que deseja remover, ou use **Selecionar não usadas**, e depois **Excluir**: elas vão para a Lixeira do sistema junto com os arquivos de cursor e câmera. Se um projeto ainda usa uma tomada selecionada, a confirmação nomeia esse projeto, que perderá essa mídia. Se a Lixeira recusar, o OpenScreen pergunta antes de excluí-las permanentemente. As tomadas usadas pelo projeto aberto no editor aparecem na lista, mas não podem ser excluídas.
