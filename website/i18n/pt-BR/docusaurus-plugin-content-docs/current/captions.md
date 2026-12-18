---
id: captions
title: Legendas e transcrição
sidebar_position: 7
description: "Transcreva no seu dispositivo com o Whisper, personalize as legendas e edite a fala e o vídeo pelo texto. Conheça a narração, a voz e a sincronização labial da prévia do OpenScreen 3 para Windows."
keywords:
  - legendas automáticas
  - legendar vídeo
  - transcrição com Whisper
  - transcrição offline
  - tradução de legendas
  - editar vídeo pela transcrição
---

# Legendas e transcrição

O Whisper transcreve sua gravação **no próprio dispositivo**. Depois de baixar o modelo, você pode transcrever sem conexão com a internet. O texto serve de base para as legendas e permite editar a gravação.

Os controles de transcrição e legendas descritos a seguir são os do OpenScreen 2.5.0. Se estiver testando a prévia do OpenScreen 3 para Windows, vá para o [novo editor de transcrição](#openscreen-3-on-windows). A tradução, a geração de voz e a sincronização labial são opcionais e podem usar serviços online.

## Transcrição {#transcribing}

Cada clipe tem a própria transcrição. Você pode gerá-la de duas formas:

- Na área **Mídia** — selecione o cartão de um arquivo e clique em **Regenerar**. É também ali que você força um dos 100 idiomas do Whisper em **Regenerar em**, em vez de deixar a detecção em **Automático**, e onde fica o status de cada arquivo (Transcrição pendente, Transcrevendo, Transcrição pronta, Falha na transcrição e os outros listados em [Biblioteca de mídia](./media-library.md#media-mode)).
- Na aba **Transcrição** do inspetor do editor — **Transcrever agora** roda o mesmo processo na mídia atual.

O motor whisper.cpp vem dentro do app; o modelo, não. A primeira execução o baixa de huggingface.co (~264 MB, verificado por SHA-256 e gravado de forma atômica, para que um download pela metade nunca seja usado) — o único momento em que a transcrição precisa de rede. Depois disso, ela é totalmente offline, em um backend escolhido em tempo de execução: Metal no Apple Silicon, Vulkan no Windows e no Linux com alternativa em CPU, e CPU nos Macs Intel.

Os tempos de cada palavra vêm dos timestamps de tokens por DTW do próprio Whisper e depois são reancorados no áudio em si — cada limite é puxado de volta para o momento mais silencioso logo antes dele. É isso que faz um corte feito pela transcrição cair onde a palavra realmente começa, e não uma sílaba depois.

## Legendas {#captions}

As legendas são uma **visualização ao vivo da transcrição**, não um texto gerado que você precisa manter depois. Altere a transcrição, as configurações das legendas ou mova clipes na linha do tempo, e os blocos de legenda acompanham já no quadro seguinte — não há etapa de regeneração nem cópia desatualizada para conciliar.

Na aba **Transcrição** do inspetor, clique em **Legendas**:

| Seção | Controles |
|---|---|
| **Mostrar legendas** | Liga/desliga geral, para a pré-visualização e para a exportação. |
| **Idioma** | *Original (transcrição)* ou qualquer camada de tradução que você tenha gerado. |
| **Texto** | Fonte, tamanho, negrito, cor do texto. |
| **Fundo** | Caixa **Nenhuma**, **Escura** ou **Clara** atrás do texto, e a opacidade dela. |
| **Posição** | **Base** ou **Topo**, com a distância até essa borda (0–50% do quadro); **Esquerda**, **Centro** ou **Direita**, com a distância até esse lado (0–25%, nenhuma para Centro). |
| **Comprimento da linha** | Mínimo e máximo de palavras por linha (1–12). As linhas são montadas dentro desse intervalo. |

Tudo em **Posição** é medido em relação ao **quadro exportado**, não ao vídeo dentro dele. Quando você muda o espaçamento, as legendas continuam onde você as colocou, e podem ficar na área de espaçamento — defina a distância vertical como 0 e o texto encosta na borda superior ou inferior do quadro. As legendas longas crescem para longe da borda em que estão fixadas: uma legenda na base cresce para cima, e uma no topo cresce para baixo.

O tamanho é expresso em pixels em um quadro de 1080 de altura e é ajustado à escala da saída real, então as legendas ficam iguais em 720p, 1080p ou na resolução de origem. A pré-visualização e a exportação usam o mesmo código de layout — o que você vê é o que fica embutido. No editor e na CLI, elas só existem na forma embutida: nenhum dos dois grava um arquivo `.srt` ou `.vtt` à parte, então quem assiste ao arquivo não consegue desativar as legendas. Um agente pode gravar um com a ferramenta `exportCaptions`, sincronizado com o vídeo exportado ([Edição com IA](./ai-editing.md#letting-an-agent-make-the-whole-video)). O [comparativo de legendas locais](/features/captions/) cita gravadores que geram um arquivo de legenda.

### Tradução {#translation}

Escolha um idioma de destino e clique em **Traduzir**. A lista traz quinze idiomas de destino: inglês, francês, espanhol, alemão, italiano, português, holandês, polonês, turco, russo, árabe, hindi, japonês, coreano e chinês.

A tradução passa pelo provedor de LLM que você conectou (veja [Edição com IA](./ai-editing.md)) — é o único recurso de legendas que precisa de rede. Ela é armazenada **ao lado** da transcrição, nunca dentro dela: o texto original e os tempos continuam intactos, você pode voltar para *Original* a qualquer momento, e excluir uma tradução deixa a gravação exatamente como estava. Traduzir de novo depois de adicionar material só custa o material novo, e qualquer trecho que o modelo não devolva volta às palavras originais, em vez de ser inventado.

:::note
Projetos feitos com o antigo fluxo "Gerar legendas" guardam o texto das legendas como anotações de verdade, que seriam desenhadas por cima da camada ao vivo. O painel de legendas as detecta e se oferece para removê-las — ele pergunta antes, já que isso apaga dados.
:::

## Edição da transcrição {#transcript-editing}

### OpenScreen 3 no Windows {#openscreen-3-on-windows}

Abra **Edit → Transcript**. O texto de todos os clipes aparece ao lado do vídeo. Os números na margem indicam as mudanças de clipe e o tempo de reprodução. Os pontos representam as pausas. Clique em uma palavra ou pausa para ir até aquele momento do vídeo. Se você duplicou um clipe, pode editar uma cópia sem alterar as demais.

Imagine que você esqueceu uma frase durante uma demonstração. Se a tela já mostra a etapa certa durante uma pausa, clique entre os pontos e escolha **Overtype** (sobrescrever). O vídeo continua avançando durante a frase. Se precisar manter a imagem parada, use **Insert** (inserir). Essa opção acrescenta um clipe que congela o quadro atual e desloca o restante da demonstração para a frente.

O menu ao lado do cursor sugere **Insert** em um trecho com fala e **Overtype** em uma pausa ou seleção. Você pode mudar de modo antes de digitar ou gravar. As palavras existentes continuam no lugar. Se faltar tempo para o texto, use **Extend** para manter a imagem congelada pelo tempo adicional.

| O que você quer fazer | Como fazer |
|---|---|
| Corrigir um erro de transcrição | Selecione a palavra e digite a correção. Deixe **Voice** desativado para manter o áudio. As legendas acompanham o texto. |
| Mudar o que se ouve | Selecione o trecho, edite o texto e ative **Voice**. Você pode terminar as outras edições antes de gerar a mídia. |
| Silenciar a fala enquanto o vídeo continua | Selecione as palavras e pressione `Backspace` ou use **Erase voice** em uma palavra. O clipe mantém a duração, mesmo com o quadro congelado. |
| Cortar som e imagem | Selecione o trecho e pressione `Ctrl+Backspace` ou clique na tesoura. A linha do tempo fica mais curta. |
| Encurtar uma pausa | Selecione apenas pontos e pressione `Backspace`. Você também pode pressionar essa tecla no fim da pausa. |
| Recuperar um trecho | Passe o ponteiro sobre um marcador na margem de tempo para ver o que ele restaura. Clique para desfazer um corte, recuperar as palavras e o áudio gravados ou remover uma voz ou câmera gerada. |

#### Gravar na posição do cursor {#record-in-place}

Escolha um ponto e clique no microfone ou pressione `Ctrl+M`. **Insert** congela a imagem e **Overtype** reproduz o vídeo enquanto você fala. Observe o medidor de nível e pare a gravação quando terminar. A transcrição local começa nesse momento. As palavras aparecem no editor e você pode ouvir a gravação antes de escolher **Keep recording** (manter a gravação) ou **Text only** (somente texto).

#### Adicionar voz ou câmera {#add-voice-or-camera}

Selecione as palavras e escolha **Voice**, **Camera** ou ambas. Para completar os trechos em que falta mídia, use os controles **Fill in** na parte inferior. A cor violeta indica que já foi solicitada ou gerada uma voz. O sublinhado azul indica uma solicitação de câmera. Se o áudio puder ser usado, você pode adicionar uma câmera sem mudar a voz.

Abra **Generate** para conferir os trechos, a mídia em cache e as novas solicitações. Se faltar algo, siga o link para **AI Settings → Voice & Lip-Sync**. Você pode gravar uma referência de dez segundos com a câmera e o microfone. A sincronização labial usa um vídeo existente, por isso os movimentos podem se repetir em trechos mais longos.

Leia o resumo antes de escolher **Confirm generation**. As novas solicitações podem enviar o texto, o áudio e o vídeo selecionados ao fal.ai e consumir créditos. Você pode continuar trabalhando em outras partes do editor durante a geração. Use **Cancel** para interrompê-la.

Para remover apenas a câmera gerada, clique no marcador correspondente na margem. Se havia uma webcam, a imagem original volta a aparecer. Caso contrário, você vê apenas a tela. Ao remover uma voz gerada, o texto digitado é mantido e você volta a ouvir o som ou o silêncio anterior.

### OpenScreen 2.5.0 {#openscreen-250}

A aba **Transcrição** mostra a transcrição agregada de todos os clipes da linha do tempo. É uma visualização em texto, ao vivo, da sua gravação:

- Selecione uma palavra ou várias palavras seguidas e pressione `Backspace`/`Delete` para marcar esse trecho como pulado — ele é cortado da reprodução e da exportação, exatamente como uma região de recorte na linha do tempo, só que controlado pelo texto.
- Os trechos pulados aparecem riscados em vermelho. Passe o mouse sobre um deles para restaurá-lo.
- Os silêncios aparecem marcados no texto e podem ser cortados ou restaurados do mesmo jeito.

Nenhum upload, nenhuma nuvem — isso funciona sobre a transcrição que já está no seu projeto.
