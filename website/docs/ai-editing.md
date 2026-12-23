---
id: ai-editing
title: AI editing
sidebar_position: 8
description: "Use your own agent over MCP or connect a model to the editor’s chat. Review edits, control access and approve voice and avatar requests."
keywords:
  - AI video editing
  - LLM video editor
  - chat editing
  - bring your own key
  - privacy
---

# AI editing

Open the project in the editor for chat, or close it before editing with a separate agent over MCP.

## Using Claude Code, Codex or another MCP client

```sh
openscreen-mcp --projects-dir "/path/to/projects"
```

Your agent can inspect a closed project with `listProjects` and `getProjectSummary`. For edits, start the server with `--allow-edits` and create a checkpoint with `createCheckpoint`. Use `restoreCheckpoint` to go back.

[Connect OpenScreen](./guides/agent-demo.md#connect-openscreen)

## Letting an agent make the whole video

Have your agent write the script and record the app with its own tools, or give it a take to import. Ask it to show the planned cuts and review the voice and avatar with `reviewNarration` before any paid generation.

[Demo with an agent](./guides/agent-demo.md) · [Voice and avatar](./voice-and-avatar.md) · [CLI](./cli.md)

## Connecting a provider

Each project has its own chat history. In **AI settings**, choose your provider and model. Add the provider’s API key if required. The model can receive your messages and the project information the chat reads, including the transcript.

The chat can use a model such as Claude, Gemini or OpenAI. For a local endpoint, select the custom provider and enter the server address and model name.

## Using the agent

> Zoom in when I click Share. Return to the full window when the link appears. Leave the audio alone.

Play through the change. Use `Ctrl+Z` or `⌘Z` to undo it in the editor. Automatic zooms based on recorded clicks work locally without a chat provider.

[Custom effects](./effects.md) · [Translation](./captions.md#translation)
