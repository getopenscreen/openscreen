---
id: cli
title: "Linha de comando do OpenScreen"
sidebar_label: CLI
description: "Liste projetos, valide um arquivo, examine uma cena e exporte um MP4 ou GIF com openscreen-cli."
---

# Linha de comando do OpenScreen

Liste projetos, valide um arquivo, examine uma cena e exporte um MP4 ou GIF com openscreen-cli.

## Como executar a CLI {#running-the-cli}

Os exemplos supõem que o executável está no `PATH`. Caso contrário, informe o caminho completo. No PowerShell, na pasta do programa, use `.\openscreen-cli.exe`.

- Windows · `openscreen-cli.exe`
- macOS · `/Applications/OpenScreen.app/Contents/MacOS/openscreen-cli`
- Linux (`.deb`) · `/usr/bin/openscreen-cli`

## Linha de comando nativa {#native-cli}

Use o executável `openscreen-cli` incluído no OpenScreen. Na pasta do projeto, escolha um nome de saída que ainda não exista. A exportação renderiza as mídias salvas localmente e nunca inicia a geração de voz ou de avatar.

### Arquivos de projeto {#project-files}

Troque o caminho de exemplo pela pasta de projetos. Use `info` para consultar um arquivo e `validate` para conferir sua estrutura. A opção `--json` facilita o processamento da saída em scripts.

```sh
openscreen-cli projects list --projects-dir "/path/to/projects" --json
openscreen-cli info demo.openscreen --json
openscreen-cli validate demo.openscreen --json
```

## Exportação {#export}

Com `scene`, examine a composição nas dimensões e taxa de quadros desejadas. Use as mesmas dimensões em `export`. Escolha `balanced` ou `high` para a qualidade do MP4.

```sh
openscreen-cli scene demo.openscreen --width 1920 --height 1080 --fps 30 --out scene.json
openscreen-cli export demo.openscreen --out demo-01.mp4 --width 1920 --height 1080 --fps 30 --quality high
openscreen-cli export demo.openscreen --out demo-01.gif --fps 15
```

## Telas, CI e servidores {#displays-ci-and-servers}

Disponibilize o projeto, as mídias e os drivers gráficos no computador de exportação. Grave pelo aplicativo ou pelas ferramentas do seu agente. O comando a seguir inicia um servidor MCP local somente para leitura.

```sh
openscreen-cli mcp --projects-dir "/path/to/projects"
```

[Conecte o OpenScreen](./guides/agent-demo.md#connect-openscreen) · [Arquivos de legenda separados](./captions.md#subtitle-files)
