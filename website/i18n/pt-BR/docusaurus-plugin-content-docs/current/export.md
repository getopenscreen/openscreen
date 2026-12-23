---
id: export
title: Exportar gravações de tela em MP4 ou GIF
sidebar_position: 9
sidebar_label: Exportação
description: "Exporte do OpenScreen em MP4 (720p, 1080p ou resolução de origem, H.264) ou GIF animado, e veja como a GPU renderiza e codifica em cada sistema."
keywords:
  - exportar MP4
  - H.264
  - GIF animado
  - exportar vídeo
  - 1080p
---

# Exportar gravações de tela em MP4 ou GIF

Clique em **Exportar** na barra superior para abrir a caixa de diálogo de exportação.

## Formatos {#formats}

- **MP4** — qualidade **Baixa** (720p), **Média** (1080p) ou **Alta** (resolução de origem); taxa de quadros de 24 / 30 / 60 fps; codec **H.264**.
- **GIF** — taxa de quadros de 15 / 20 / 25 / 30 fps, tamanho Small / Medium / Large / Original e a opção **Repetir GIF**.

## Resolução {#resolution}

Comece em 1080p para uma demonstração. Confira as dimensões após recortar ou mudar o layout. Escolha **Origem** para calcular a resolução a partir dos clipes.

## Como exportar {#exporting}

1. Configure o formato e a qualidade e clique em **Exportar**.
2. Escolha onde salvar na caixa de diálogo de arquivos do sistema.
3. A caixa de diálogo mostra o progresso real do codificador: quadros renderizados sobre o total, mais uma estimativa de tempo restante, e depois uma fase de gravação do arquivo.
4. Se der certo, **Mostrar na pasta** leva direto ao arquivo.

Confira o enquadramento, a última legenda e as transições entre voz gravada e gerada no arquivo exportado. Para automatizar a exportação, use a [linha de comando](./cli.md#native-cli).

## Arquivos de legenda separados {#subtitle-files}

Para que o público possa ativar e desativar as legendas, escolha **Exportar SRT** ou **Exportar VTT** nos ajustes de legenda. Oculte as legendas antes de exportar o vídeo para evitar texto duplicado. Um agente pode gerar os mesmos arquivos com `exportCaptions`.

[Legendas](./captions.md#captions)

## Como o MP4 é renderizado {#how-mp4-is-rendered}

O OpenScreen usa a captura nativa do sistema e a GPU para a prévia e a renderização final. O codificador depende do hardware e dos drivers.

As exportações MP4 e GIF funcionam no Windows, no macOS e no Linux. O que muda é a velocidade no Linux: o H.264 só usa a GPU quando o VAAPI e o dispositivo Vulkan dão suporte, e recorre a um codificador por software nos demais casos. A nota [Exportação MP4 no Linux](./installation.md#platform-differences) lista o que o caminho pela GPU exige.

## Arquivo exportado vs. arquivo de projeto {#exported-file-vs-project-file}

Guarde o arquivo `.openscreen` junto com as mídias originais. O projeto é salvo automaticamente. Exporte uma cópia para compartilhar.

[Como salvar seu trabalho](./editing-timeline.md#saving-your-work)
