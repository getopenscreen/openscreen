---
id: ai-editing
title: Edição com IA
sidebar_position: 8
description: "Use seu agente via MCP ou conecte um modelo ao chat do editor. Revise alterações, controle o acesso e aprove solicitações de voz e avatar."
keywords:
  - edição de vídeo com IA
  - editor de vídeo com LLM
  - editar vídeo por chat
  - use sua própria chave de API
  - privacidade
---

# Edição com IA

Abra o projeto no editor para usar o chat. Feche-o antes de editar com um agente externo via MCP.

## Como usar o Claude Code, o Codex ou outro cliente MCP {#using-claude-code-codex-or-another-mcp-client}

```sh
openscreen-mcp --projects-dir "/path/to/projects"
```

Seu agente pode examinar um projeto fechado com `listProjects` e `getProjectSummary`. Para editar, inicie o servidor com `--allow-edits` e crie um ponto de restauração com `createCheckpoint`. Use `restoreCheckpoint` para voltar a esse estado.

[Conecte o OpenScreen](./guides/agent-demo.md#connect-openscreen)

## Como deixar um agente fazer o vídeo inteiro {#letting-an-agent-make-the-whole-video}

Peça ao agente que escreva o roteiro e grave o aplicativo com as próprias ferramentas ou forneça uma gravação para importar. Peça para ver os cortes e revisar voz e avatar com `reviewNarration` antes de qualquer geração paga.

[Demonstração com agente](./guides/agent-demo.md) · [Voz e avatar](./voice-and-avatar.md) · [CLI](./cli.md)

## Como conectar um provedor {#connecting-a-provider}

Cada projeto tem seu histórico de chat. Nas **configurações de IA**, escolha o provedor e o modelo. Adicione a chave de API se necessário. O modelo pode receber suas mensagens e os dados que o chat consultar no projeto, como a transcrição.

O chat aceita modelos como Claude, Gemini e OpenAI. Para um modelo local, selecione o provedor personalizado e informe o endereço do servidor e o nome do modelo.

## Como usar o agente {#using-the-agent}

> Aproxime a imagem quando eu clicar em Compartilhar. Mostre a janela inteira de novo quando o link aparecer. Mantenha o áudio como está.

Reproduza a mudança. Use `Ctrl+Z` ou `⌘Z` para desfazer no editor. O zoom automático baseado nos cliques gravados funciona localmente sem provedor de IA.

[Efeitos personalizados](./effects.md) · [Tradução](./captions.md#translation)
