---
id: agent-demo
title: Crie uma demonstração de produto com seu agente
sidebar_label: Demonstração com agente
description: "Prepare o roteiro, a voz e o avatar com seu agente no OpenScreen e exporte o vídeo em MP4."
---

# Crie uma demonstração de produto com seu agente

Escolha uma tarefa que o público possa repetir. No vídeo da página inicial, criamos uma paleta a partir de uma foto e a compartilhamos. Você também pode [gravar a demonstração por conta própria](./product-demo-video.md) e ir direto para a edição.

## Dê instruções ao agente {#give-your-agent-a-brief}

> Abra o Nuance no ambiente de demonstração. Mostre como arrastar uma foto para o aplicativo, ajustar uma cor e copiar o link de compartilhamento. Escreva um roteiro com três cenas e grave as etapas. Adicione minha voz e meu avatar. Aproxime a imagem quando eu explicar cada ação. Antes de gerar conteúdo pago, mostre o que será enviado e aguarde minha aprovação. Salve um MP4 em 1080p no meu computador.

## Conecte o OpenScreen {#connect-openscreen}

Nas configurações de MCP do agente, adicione o executável `openscreen-mcp` (`openscreen-mcp.exe` no Windows) como servidor local via stdio. Substitua o caminho de exemplo pelo caminho absoluto da pasta de projetos. Para acesso somente leitura, remova `--allow-edits`.

```sh
openscreen-mcp --projects-dir "/path/to/projects" --allow-edits
```

O agente precisa de ferramentas separadas para operar o aplicativo e gravar a tela. Ele também pode importar uma gravação existente. Feche o projeto no editor e mantenha os arquivos originais no lugar.

Para solicitações pagas, o servidor stdio independente lê `FAL_KEY` ou `FAL_API_KEY` do ambiente de inicialização. O aplicativo pode usar a chave salva. Mantenha as chaves fora dos prompts e dos argumentos das ferramentas. Ao se reconectar, crie outro ponto de restauração antes de editar.

## Da gravação ao MP4 {#from-recording-to-mp4}

1. **Prepare a edição.** Peça ao agente que crie um projeto com `createProject`, salve um ponto de restauração com `createCheckpoint` e importe a gravação com `importRecording`. Se houver fala, `transcribeClip` usa um modelo Whisper instalado localmente.

2. **Ajustar o roteiro.** Leia o resultado de `getNarration` e passe a `revision` como `expectedRevision` para `editNarration`. A operação `write` no modo `overtype` usa o tempo disponível. Use `insert` para congelar a imagem. Simule a primeira frase com o identificador e a revisão atuais do projeto.

    ```json
    {
      "projectId": "demo",
      "expectedRevision": "<revision>",
      "preview": true,
      "edit": {
        "op": "write",
        "mode": "insert",
        "target": {
          "start": 0,
          "end": 0
        },
        "text": "Let's turn a photo into a palette."
      }
    }
    ```

    Remova `preview` para salvar. Leia as posições atualizadas e solicite a voz e a câmera do trecho com `setMedia`. Para manter a voz existente, use `voice: false` e `camera: true`.

3. **Escolha o avatar.** Grave-se de frente com a câmera fixa. Informe o caminho absoluto do MP4 em `avatarReference.videoSamplePath` para esta solicitação. Você pode incluir um WAV para clonar a voz. Use apenas imagens e vozes que tenha autorização para reproduzir.

4. **Conferir o plano.** Execute `reviewNarration` localmente. Verifique as configurações pendentes, os resultados em cache, `paid` e as amostras selecionadas. Passe a mesma referência e o último `reviewId` a `generateNarration`. Só use `allowPaid: true` após autorização expressa. Se o roteiro ou arquivos mudarem, revise de novo. [O que a fal recebe](../voice-and-avatar.md#review).

    Se `ready` for `false`, siga as instruções de `setup` e confira o plano de novo. Com `avatarReference`, `videoUsed` e `voiceSampleUsed` indicam se as amostras foram selecionadas.

5. **Assista ao resultado.** Execute `validateDocument` e depois `exportVideo`. Confira as pausas e o rosto no início de cada zoom. Se só precisar ajustar a câmera, mantenha a voz. Em `outputPath`, informe o caminho absoluto de um arquivo `.mp4` novo. A exportação só usa as mídias já presentes no projeto.

:::note
Use caminhos absolutos locais para o MP4 (até 128 MiB) e, se necessário, o WAV em `avatarReference.voiceSamplePath` (até 16 MiB). Cada arquivo deve durar de 1 a 60 segundos. Uma gravação utilizável da webcam tem prioridade. A sincronização labial usa até oito segundos de vídeo por trecho. Os gestos podem se repetir em frases longas.
:::
