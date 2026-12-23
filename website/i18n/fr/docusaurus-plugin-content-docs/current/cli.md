---
id: cli
title: "Ligne de commande OpenScreen"
sidebar_label: CLI
description: "Lister les projets, valider un fichier, examiner une scène et exporter un MP4 ou un GIF avec openscreen-cli."
---

# Ligne de commande OpenScreen

Lister les projets, valider un fichier, examiner une scène et exporter un MP4 ou un GIF avec openscreen-cli.

## Lancer la CLI {#running-the-cli}

Les exemples supposent que l’exécutable figure dans votre `PATH`. Sinon, indiquez son chemin complet. Dans PowerShell, depuis le dossier de l’exécutable, utilisez `.\openscreen-cli.exe`.

- Windows · `openscreen-cli.exe`
- macOS · `/Applications/OpenScreen.app/Contents/MacOS/openscreen-cli`
- Linux (`.deb`) · `/usr/bin/openscreen-cli`

## Ligne de commande native {#native-cli}

Utilisez l’exécutable `openscreen-cli` fourni avec OpenScreen. Depuis le dossier du projet, choisissez un nom de sortie libre. L’export utilise les médias enregistrés en local et ne lance aucune génération de voix ou d’avatar.

### Fichiers du projet {#project-files}

Remplacez le chemin de l’exemple par celui de votre dossier de projets. Utilisez `info` pour examiner un fichier et `validate` pour vérifier sa structure. L’option `--json` permet de traiter le résultat dans un script.

```sh
openscreen-cli projects list --projects-dir "/path/to/projects" --json
openscreen-cli info demo.openscreen --json
openscreen-cli validate demo.openscreen --json
```

## Export {#export}

Avec `scene`, examinez la composition à la taille et à la fréquence d’images voulues avant le rendu. Reprenez ces dimensions pour `export`. Pour la qualité du MP4, choisissez `balanced` ou `high`.

```sh
openscreen-cli scene demo.openscreen --width 1920 --height 1080 --fps 30 --out scene.json
openscreen-cli export demo.openscreen --out demo-01.mp4 --width 1920 --height 1080 --fps 30 --quality high
openscreen-cli export demo.openscreen --out demo-01.gif --fps 15
```

## Affichage, CI et serveurs {#displays-ci-and-servers}

Sur la machine qui effectue le rendu, prévoyez le projet, les fichiers sources et les pilotes graphiques. La capture se fait dans l’application ou avec les outils de votre agent. Pour MCP, la commande suivante lance un serveur local en lecture seule.

```sh
openscreen-cli mcp --projects-dir "/path/to/projects"
```

[Connecter OpenScreen](./guides/agent-demo.md#connect-openscreen) · [Fichiers de sous-titres séparés](./captions.md#subtitle-files)
