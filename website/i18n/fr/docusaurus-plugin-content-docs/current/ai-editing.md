---
id: ai-editing
title: Montage par IA
sidebar_position: 8
description: "Utiliser votre agent via MCP ou connecter un modèle au chat de l’éditeur. Vérifier les modifications, gérer les accès et valider les demandes de voix et d’avatar."
keywords:
  - montage vidéo par IA
  - éditeur vidéo LLM
  - montage par chat
  - clé API personnelle
  - confidentialité
---

# Montage par IA

Ouvrez le projet dans l’éditeur pour utiliser son chat. Si vous préférez confier le montage à votre agent via MCP, fermez d’abord le projet dans l’éditeur.

## Utiliser Claude Code, Codex ou un autre client MCP {#using-claude-code-codex-or-another-mcp-client}

```sh
openscreen-mcp --projects-dir "/path/to/projects"
```

Votre agent peut examiner un projet fermé avec `listProjects` et `getProjectSummary`. Pour autoriser les modifications, lancez le serveur avec `--allow-edits` et créez un point de restauration avec `createCheckpoint`. Utilisez `restoreCheckpoint` pour revenir à cet état.

[Connecter OpenScreen](./guides/agent-demo.md#connect-openscreen)

## Laisser un agent faire toute la vidéo {#letting-an-agent-make-the-whole-video}

Demandez à l’agent d’écrire le script et de filmer l’application avec ses propres outils ou donnez-lui une prise à importer. Faites-lui présenter les coupes prévues et vérifier la voix et l’avatar avec `reviewNarration` avant toute génération payante.

[Démo avec un agent](./guides/agent-demo.md) · [Voix et avatar](./voice-and-avatar.md) · [CLI](./cli.md)

## Connecter un fournisseur {#connecting-a-provider}

Chaque projet a son propre historique de discussion. Dans les **réglages de l’IA**, choisissez le fournisseur et le modèle. Ajoutez une clé API si le fournisseur en demande une. Le modèle peut recevoir vos messages et les éléments du projet que le chat consulte, dont la transcription.

Vous pouvez choisir Claude, Gemini ou un modèle d’OpenAI. Pour un modèle local, sélectionnez le fournisseur personnalisé et saisissez l’adresse du serveur et le nom du modèle.

## Utiliser l'agent {#using-the-agent}

> Quand je clique sur Partager, zoome sur le bouton. Reviens à la fenêtre entière dès que le lien apparaît. Garde le son tel quel.

Relisez le passage. Dans l’éditeur, `Ctrl+Z` ou `⌘Z` annule la modification. Les zooms automatiques basés sur les clics fonctionnent en local sans fournisseur d’IA.

[Effets personnalisés](./effects.md) · [Traduction](./captions.md#translation)
