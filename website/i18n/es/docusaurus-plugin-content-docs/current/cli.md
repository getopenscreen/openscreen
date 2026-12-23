---
id: cli
title: "Línea de comandos de OpenScreen"
sidebar_label: CLI
description: "Enumera proyectos, valida un archivo, inspecciona una escena y exporta un MP4 o GIF con openscreen-cli."
---

# Línea de comandos de OpenScreen

Enumera proyectos, valida un archivo, inspecciona una escena y exporta un MP4 o GIF con openscreen-cli.

## Ejecutar la CLI {#running-the-cli}

Los ejemplos suponen que el ejecutable está en tu `PATH`. En caso contrario, indica la ruta completa. En PowerShell usa `.\openscreen-cli.exe` desde la carpeta del ejecutable.

- Windows · `openscreen-cli.exe`
- macOS · `/Applications/OpenScreen.app/Contents/MacOS/openscreen-cli`
- Linux (`.deb`) · `/usr/bin/openscreen-cli`

## Línea de comandos nativa {#native-cli}

Usa el ejecutable `openscreen-cli` incluido en OpenScreen. Desde la carpeta del proyecto, elige un nombre de salida libre. La exportación procesa los archivos guardados en local y nunca genera una voz ni un avatar.

### Archivos del proyecto {#project-files}

Sustituye la ruta de ejemplo por la carpeta de proyectos. Usa `info` para consultar un archivo y `validate` para verificar su estructura. La opción `--json` facilita procesar la salida desde un script.

```sh
openscreen-cli projects list --projects-dir "/path/to/projects" --json
openscreen-cli info demo.openscreen --json
openscreen-cli validate demo.openscreen --json
```

## Exportación {#export}

Con `scene` comprueba la composición a la resolución y frecuencia deseadas antes de renderizar. Usa las mismas dimensiones para `export`. Elige `balanced` o `high` para la calidad del MP4.

```sh
openscreen-cli scene demo.openscreen --width 1920 --height 1080 --fps 30 --out scene.json
openscreen-cli export demo.openscreen --out demo-01.mp4 --width 1920 --height 1080 --fps 30 --quality high
openscreen-cli export demo.openscreen --out demo-01.gif --fps 15
```

## Pantallas, CI y servidores {#displays-ci-and-servers}

El equipo de exportación necesita el proyecto, los archivos originales y los controladores gráficos. Graba en la aplicación o con las herramientas del agente. Este comando inicia un servidor MCP local de solo lectura.

```sh
openscreen-cli mcp --projects-dir "/path/to/projects"
```

[Conecta OpenScreen](./guides/agent-demo.md#connect-openscreen) · [Archivos de subtítulos separados](./captions.md#subtitle-files)
