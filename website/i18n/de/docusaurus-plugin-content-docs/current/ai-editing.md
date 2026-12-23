---
id: ai-editing
title: KI-Bearbeitung
sidebar_position: 8
description: "Nutze deinen Agenten über MCP oder verbinde ein Modell mit dem Editor-Chat. Prüfe Änderungen und bestätige Anfragen für Stimme und Avatar."
keywords:
  - KI-Videobearbeitung
  - LLM-Videoeditor
  - Bearbeitung per Chat
  - eigener API-Schlüssel
  - Datenschutz
---

# KI-Bearbeitung

Öffne das Projekt für den Chat im Editor. Schließe es vor der Bearbeitung durch einen externen Agenten über MCP.

## Claude Code, Codex oder einen anderen MCP-Client nutzen {#using-claude-code-codex-or-another-mcp-client}

```sh
openscreen-mcp --projects-dir "/path/to/projects"
```

Mit `listProjects` und `getProjectSummary` kann dein Agent ein geschlossenes Projekt prüfen. Für Änderungen starte den Server mit `--allow-edits` und setze mit `createCheckpoint` einen Sicherungspunkt. Mit `restoreCheckpoint` stellst du diesen Stand wieder her.

[OpenScreen verbinden](./guides/agent-demo.md#connect-openscreen)

## Einen Agenten das ganze Video erstellen lassen {#letting-an-agent-make-the-whole-video}

Lass den Agenten das Skript schreiben und die App mit eigenen Werkzeugen aufnehmen oder gib ihm eine Aufnahme zum Import. Lass dir die Schnitte zeigen und Stimme und Avatar mit `reviewNarration` prüfen, bevor Kosten entstehen.

[Demo mit Agent](./guides/agent-demo.md) · [Stimme und Avatar](./voice-and-avatar.md) · [CLI](./cli.md)

## Einen Anbieter verbinden {#connecting-a-provider}

Jedes Projekt hat seinen eigenen Chatverlauf. Wähle in den **KI-Einstellungen** Anbieter und Modell. Gib bei Bedarf den API-Schlüssel ein. Das Modell kann Nachrichten und vom Chat gelesene Projektdaten wie das Transkript erhalten.

Der Chat unterstützt etwa Claude, Gemini und OpenAI. Für ein lokales Modell wähle den benutzerdefinierten Anbieter und trage Serveradresse und Modellnamen ein.

## Den Agenten nutzen {#using-the-agent}

> Zoome auf die Schaltfläche, wenn ich auf Teilen klicke. Zeige wieder das ganze Fenster, sobald der Link erscheint. Lass den Ton unverändert.

Spiele die Änderung ab. Mit `Ctrl+Z` oder `⌘Z` machst du sie im Editor rückgängig. Automatische Zooms anhand aufgezeichneter Klicks funktionieren lokal ohne KI-Anbieter.

[Eigene Effekte](./effects.md) · [Übersetzung](./captions.md#translation)
