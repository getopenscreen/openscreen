---
id: cli
title: "OpenScreen command line"
sidebar_label: CLI
description: "List projects, validate a project file, inspect a scene and export an MP4 or GIF with openscreen-cli."
---

# OpenScreen command line

List projects, validate a project file, inspect a scene and export an MP4 or GIF with openscreen-cli.

## Running the CLI

The examples assume the executable is on your `PATH`. Otherwise use its full path. In PowerShell, use `.\openscreen-cli.exe` from the folder containing the executable.

- Windows · `openscreen-cli.exe`
- macOS · `/Applications/OpenScreen.app/Contents/MacOS/openscreen-cli`
- Linux (`.deb`) · `/usr/bin/openscreen-cli`

## Native command line {#native-cli}

Use the `openscreen-cli` executable included with OpenScreen. From the project folder, choose an unused output name. Export renders saved media locally and never starts voice or avatar generation.

### Project files {#project-files}

Replace the example folder with your projects folder. Use `info` to inspect a file and `validate` to check its structure. The `--json` flag makes their output easy to parse.

```sh
openscreen-cli projects list --projects-dir "/path/to/projects" --json
openscreen-cli info demo.openscreen --json
openscreen-cli validate demo.openscreen --json
```

## Export {#export}

Use `scene` to inspect the composition at a given size and frame rate before rendering. Set the same dimensions for `export`. Choose `balanced` or `high` for MP4 quality.

```sh
openscreen-cli scene demo.openscreen --width 1920 --height 1080 --fps 30 --out scene.json
openscreen-cli export demo.openscreen --out demo-01.mp4 --width 1920 --height 1080 --fps 30 --quality high
openscreen-cli export demo.openscreen --out demo-01.gif --fps 15
```

## Displays, CI and servers

Make the project, media files and graphics drivers available on the machine that runs the export. Recording takes place in the app or with your agent’s own capture tools. For MCP, the following command starts a local read-only server.

```sh
openscreen-cli mcp --projects-dir "/path/to/projects"
```

[Connect OpenScreen](./guides/agent-demo.md#connect-openscreen) · [Separate subtitle files](./captions.md#subtitle-files)
