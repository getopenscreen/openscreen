---
id: captions
title: Legendas e transcrição
sidebar_position: 7
description: "Transcreva localmente com o Whisper, corrija legendas, corte o vídeo ou insira uma frase no OpenScreen."
keywords:
  - legendas automáticas
  - legendar vídeo
  - transcrição com Whisper
  - transcrição offline
  - tradução de legendas
  - editar vídeo pela transcrição
---

import DemoLoop from "@site/src/components/DemoLoop";

# Legendas e transcrição

Abra **Transcrição** com o clipe na linha do tempo. Se faltar texto, inicie a transcrição e deixe o Whisper baixar um modelo se necessário. Depois disso, é possível transcrever offline.

## Transcrição {#transcribing}

Em gravações com faixas separadas, o Whisper transcreve apenas o microfone. O áudio do sistema e a música adicionada não geram texto. Em um vídeo importado, confira o áudio do arquivo original. Ao mover uma gravação, mantenha `-voice.wav` e `-system.wav` junto ao vídeo.

## Edição da transcrição {#transcript-editing}

Abra a transcrição com clipes na linha do tempo. Você pode editar todos os clipes como um texto contínuo no Windows, macOS e Linux. Clique em uma palavra para ir ao quadro correspondente.

- **Corrigir uma legenda.** Substitua a palavra incorreta. Em um clipe gravado, digitar ou pressionar `Backspace` altera o roteiro e mantém a gravação. Para mudar o que se ouve, [revise a geração de voz](./voice-and-avatar.md).
- **Remover uma frase do vídeo.** Selecione a frase e escolha **Cut video**. A reprodução pula o trecho riscado. Use o controle de restauração do corte para recuperá-lo.
- **Adicionar uma frase sem sobrescrever a seguinte.** Clique com o botão direito na posição desejada, escolha **Insert clip** e digite. A imagem fica congelada enquanto a frase é falada e os clipes seguintes se deslocam.

Use `Ctrl+Z` ou `⌘Z` para desfazer uma única edição. **Restore originals…** redefine de uma só vez as alterações de texto, os cortes, as inserções e as gravações geradas, mesmo depois de reabrir o projeto. Leia o aviso antes de confirmar.

<DemoLoop name="edit-by-transcript" />

## Legendas {#captions}

As legendas são uma **visualização ao vivo da transcrição**, não um texto gerado que você precisa manter depois. Altere a transcrição, as configurações das legendas ou mova clipes na linha do tempo, e os blocos de legenda acompanham já no quadro seguinte — não há etapa de regeneração nem cópia desatualizada para conciliar.

Na aba **Transcrição** do inspetor, clique em **Legendas**:

| Seção | Controles |
|---|---|
| **Mostrar legendas** | Liga/desliga geral, para a pré-visualização e para a exportação. |
| **Idioma** | *Original (transcrição)* ou qualquer camada de tradução que você tenha gerado. |
| **Texto** | Fonte, tamanho, negrito, cor do texto. |
| **Fundo** | Caixa **Nenhuma**, **Escura** ou **Clara** atrás do texto, e a opacidade dela. |

### Tradução {#translation}

Escolha o idioma de destino e clique em **Traduzir**. O OpenScreen envia o texto ao [provedor de IA configurado](./ai-editing.md). Selecione o idioma original para voltar à transcrição.

## Arquivos de legenda separados {#subtitle-files}

Para que o público possa ativar e desativar as legendas, escolha **Exportar SRT** ou **Exportar VTT** nos ajustes de legenda. Oculte as legendas antes de exportar o vídeo para evitar texto duplicado. Um agente pode gerar os mesmos arquivos com `exportCaptions`.

[Voz e avatar](./voice-and-avatar.md) · [Exportação](./export.md)
