---
id: ai-editing
title: Edición con IA
sidebar_position: 8
description: "Usa tu agente por MCP o conecta un modelo al chat del editor. Revisa cambios, controla el acceso y aprueba las solicitudes de voz y avatar."
keywords:
  - edición de video con IA
  - editor de video con LLM
  - editar video por chat
  - usar tu propia clave API
  - privacidad
---

# Edición con IA

Abre el proyecto en el editor para usar el chat. Ciérralo antes de editar con un agente externo por MCP.

## Usar Claude Code, Codex u otro cliente MCP {#using-claude-code-codex-or-another-mcp-client}

```sh
openscreen-mcp --projects-dir "/path/to/projects"
```

Tu agente puede examinar un proyecto cerrado con `listProjects` y `getProjectSummary`. Para editar, inicia el servidor con `--allow-edits` y crea un punto de restauración con `createCheckpoint`. Para recuperarlo usa `restoreCheckpoint`.

[Conecta OpenScreen](./guides/agent-demo.md#connect-openscreen)

## Dejar que un agente haga todo el video {#letting-an-agent-make-the-whole-video}

Pide al agente que escriba el guion y grabe la aplicación con sus herramientas o dale una toma para importar. Pídele los cortes previstos y una revisión de voz y avatar con `reviewNarration` antes de cualquier generación de pago.

[Demo con un agente](./guides/agent-demo.md) · [Voz y avatar](./voice-and-avatar.md) · [CLI](./cli.md)

## Conectar un proveedor {#connecting-a-provider}

Cada proyecto tiene su propio historial de chat. En **Ajustes de IA**, elige proveedor y modelo. Añade la clave API si hace falta. El modelo puede recibir tus mensajes y los datos del proyecto que consulte el chat, incluida la transcripción.

El chat admite modelos de Claude, Gemini y OpenAI, entre otros. Para usar un modelo local, selecciona el proveedor personalizado e indica la dirección del servidor y el nombre del modelo.

## Usar el agente {#using-the-agent}

> Acerca la imagen cuando haga clic en Compartir. Vuelve a mostrar toda la ventana cuando aparezca el enlace. Deja el audio intacto.

Reproduce el cambio. Usa `Ctrl+Z` o `⌘Z` para deshacerlo en el editor. Los zooms automáticos basados en clics funcionan en local sin proveedor de IA.

[Efectos personalizados](./effects.md) · [Traducción](./captions.md#translation)
