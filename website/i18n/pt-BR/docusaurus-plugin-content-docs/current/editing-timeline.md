---
id: editing-timeline
title: Edição e linha do tempo
sidebar_position: 6
description: "Organize clipes, leia formas de onda e ajuste zooms, cortes, layouts de câmera, velocidade e anotações no OpenScreen."
keywords:
  - editor de vídeo com linha do tempo
  - regiões de zoom
  - rampa de velocidade
  - anotações
  - suavização do cursor
  - edição com várias faixas
---

# Edição e linha do tempo

O editor tem três modos, alternados pelo controle segmentado na barra superior:

| Modo | Para que serve |
|---|---|
| **Mídia** | Os clipes do projeto: importar, pesquisar, ver transcrições, arrastar para a linha do tempo. Veja [Biblioteca de mídia](./media-library.md). |
| **Editar** | A pré-visualização, o inspetor flutuante e a linha do tempo completa. É aqui que o projeto é realmente editado. |
| **Gravar** | Preparação de uma nova gravação — microfone, câmera, áudio do sistema, cursor. Veja [Gravação](./recording.md#recording-from-the-editor-rec-mode). |

Tudo o que vem abaixo descreve o modo **Editar**: uma pré-visualização redimensionável em cima e a linha do tempo embaixo. Arraste a alça entre as duas para redistribuir o espaço.

Abra a [transcrição](./captions.md#transcript-editing) para corrigir um nome, cortar uma frase ou congelar a imagem enquanto acrescenta uma explicação.

![OpenScreen no Windows com os fundos ao lado da prévia e as faixas de zoom e câmera abaixo](/img/guides/studio-en.webp)

## Inspetor flutuante {#floating-inspector}

| Aba | O que controla |
|---|---|
| **Composição** | Use um quadro horizontal para um site e vertical para o celular. Um fundo estático ajuda a acompanhar o cursor. |
| **Layout da câmera** | Confira se o clipe tem uma faixa de câmera ou [adicione um avatar](./voice-and-avatar.md) antes de escolher um layout com câmera. |
| **Áudio** | O nível de saída, aplicado da mesma forma na pré-visualização e na exportação. |
| **Cursor** | Só faz sentido para gravações feitas no modo de cursor editável, no Windows, no macOS ou no Linux. Mostrar/ocultar e ocultar automaticamente, o estilo do cursor com a chave **Cursor 3D**, os tipos de cursor (cada tipo que o vídeo mostra, desenhado como foi gravado ou como a seta), controles deslizantes de tamanho (até oito vezes o cursor do sistema), suavização e desfoque de movimento, o rebote ao clicar (Nenhum, Leve, Forte) e **Impacto do clique**, que empurra a tela para trás a cada clique, com qualquer câmera. |
| **Transcrição** | A transcrição agregada de todos os clipes, editável — veja [Edição da transcrição](./captions.md#transcript-editing). O botão **Legendas** ativa as legendas, define o estilo delas e as traduz — veja [Legendas e transcrição](./captions.md#captions). |

Selecionar uma região na linha do tempo (um bloco de zoom, recorte, anotação, velocidade ou Câmera em Tela Cheia) troca o conteúdo da aba por um inspetor dessa região, descrito abaixo junto com cada tipo de região.

## Barra de ferramentas da linha do tempo {#timeline-toolbar}

- **Melhoria automática** (ícone de varinha) — um menu com duas ações pontuais:
  - **Zooms automáticos** — lê os cliques gravados e dá zoom neles. Sem rede, sem modelo. [Zoom automático](/features/auto-zoom/) explica como os zooms são posicionados.
  - **Cortes inteligentes** (marcado *Com IA*) — em vez disso, passa o trabalho para o agente de IA, que precisa de um [provedor conectado](./ai-editing.md).
- **Velocidade** (`S`) — adiciona uma região de mudança de velocidade no cursor de reprodução.
- **Comentário** (`A`) — adiciona uma anotação no cursor de reprodução.
- Posicione o indicador no início da pausa, pressione `T` e arraste as bordas do corte até cobrir a pausa. Ouça a transição.
- **Adicionar Zoom** (`Z`) — coloca uma região de zoom animada no cursor de reprodução.
- **Foco automático** (mira) — botão liga/desliga; quando ativado, todas as regiões de zoom seguem o cursor e o controle de foco de cada zoom fica travado.
- **Alterar o layout** (`C`)

Arraste as bordas de uma região para redimensioná-la, ou arraste o bloco para movê-lo. As regiões se alinham ao cursor de reprodução, às bordas de outras regiões e ao início/fim da linha do tempo. `Ctrl/Cmd + C` / `Ctrl/Cmd + V` copia os atributos de uma região selecionada para outra região do mesmo tipo.

**Como ler a forma de onda.** Quando as duas curvas aparecem, a de cima representa a voz gravada ou gerada e a de baixo, o áudio do sistema e as faixas adicionadas. Os pontos indicam texto que ainda precisa de voz. Ao arrastar um clipe inserido, o texto, a voz e a imagem se movem juntos.

### Regiões de zoom {#zoom-regions}

Clique em um bloco de zoom para abrir o inspetor dele:
- **Nível de Zoom** — quatro predefinições (1.5× / 1.8× / 2.2× / 3.5×) e um campo para qualquer nível de 1× a 5×.
- **Câmera 3D** — Desativada, Tela virada para a esquerda, Tela virada para a direita ou Órbita 3D (uma câmera que se move com o zoom e segue o modo de foco dele).
- **Modo de Foco** — Manual (arraste o marcador de foco na pré-visualização) ou Automático (segue o cursor gravado). Fica travado em Automático quando o botão Foco automático da barra de ferramentas está ativado.
- **Redefinir ponto de foco** — no modo manual, coloca o foco de volta no centro.

As regiões de zoom colocadas por **Melhoria automática → Zooms automáticos** abrem o mesmo inspetor. Como essa ação funciona, e como ela se compara aos zooms automáticos de outros gravadores, está em [Zoom automático](/features/auto-zoom/).

### Regiões de recorte {#trim-regions}

Posicione o indicador no início da pausa, pressione `T` e arraste as bordas do corte até cobrir a pausa. Ouça a transição.

[Edição da transcrição](./captions.md#transcript-editing)

### Regiões de velocidade {#speed-regions}

Selecione uma região de velocidade e ajuste a reprodução. Experimente 2× para uma espera longa ou 0,5× para um gesto rápido. Confira as duas transições.

### Alterar o layout {#layout-regions}

Pressione `C` no ponto desejado e escolha o layout do trecho. Mostre a tela e a câmera lado a lado, sobreponha a câmera ao vídeo ou exiba só a câmera ou a tela. Arraste as bordas para ajustar a duração.

Confira se o clipe tem uma faixa de câmera ou [adicione um avatar](./voice-and-avatar.md) antes de escolher um layout com câmera.

### Regiões de efeito {#effect-regions}

Selecione o efeito na linha do tempo. Mova o bloco para mudar o início ou arraste as bordas para ajustar a duração.

[Efeitos personalizados](./effects.md)

### Anotações {#annotations}

Quatro tipos, escolhidos na linha **Tipo** do inspetor. Trocar o tipo mantém o trecho da região e o lugar dela na imagem.

Textos, imagens e setas ficam sobre o quadro: arraste-os para onde quiser, inclusive sobre o espaçamento. Nem o espaçamento nem o tamanho da gravação os movem, e uma troca de formato mantém a forma deles. Um desfoque fica sobre a gravação, em cima do que ele esconde.

- **Texto** — conteúdo, tamanho (24, 32, 48 ou 72, ou qualquer tamanho digitado ao lado), fundo (Nenhuma / Escura / Clara), cor do texto e uma animação de entrada (Nenhuma / Esmaecer / Subir / Aparecer / Deslizar à Esquerda / Máquina de Escrever / Pulsar). A caixa de seleção é o próprio texto: arraste um canto para redimensioná-lo.
- **Imagem** — envie um JPG, PNG, GIF ou WebP.
- **Seta** — oito direções, largura do traço (1–20) e cor.
- **Desfoque** — uma máscara de privacidade. Gaussiano ou Mosaico, retângulo ou oval. Arraste e redimensione sobre a gravação, como qualquer outra anotação.

## Estilo do cursor {#cursor-styling}

Se a gravação tem dados de cursor editável (captura nativa no modo de cursor editável, no Windows, no macOS ou no Linux; [Modo do cursor](./recording.md#cursor-mode) lista o que cada plataforma grava), a aba Cursor permite ajustar estilo, tamanho, suavização, desfoque de movimento, rebote ao clicar e impacto do clique independentemente da captura bruta — o trajeto do cursor é suavizado de forma determinística, então o que você vê na pré-visualização corresponde à exportação final.

## Atalhos de teclado {#keyboard-shortcuts}

O ícone de engrenagem na barra superior abre a janela de atalhos, onde é possível reatribuir os atalhos configuráveis.

| Ação | Padrão |
|---|---|
| Adicionar Zoom | `Z` |
| Adicionar Recorte | `T` |
| Adicionar Velocidade | `S` |
| Adicionar Anotação | `A` |
| Alterar o layout | `C` |
| Adicionar áudio | `M` |
| Edição da transcrição | `V` |
| Duplicar seleção | `Ctrl/Cmd + D` |
| Reproduzir / Pausar | `Space` |
| Desfazer | `Ctrl/Cmd + Z` |
| Refazer | `Ctrl/Cmd + Shift + Z` (ou `+ Y`) |
| Excluir Selecionado (alt) | `Del` / `⌫` |
| Quadro Anterior / Próximo Quadro | `←` / `→` |

## Como salvar seu trabalho {#saving-your-work}

Guarde o arquivo `.openscreen` junto com as mídias originais. O projeto é salvo automaticamente. Exporte uma cópia para compartilhar.

Guarde uma cópia do projeto e das mídias antes de uma edição importante.

Quando estiver pronto, siga para a [Exportação](./export.md).
