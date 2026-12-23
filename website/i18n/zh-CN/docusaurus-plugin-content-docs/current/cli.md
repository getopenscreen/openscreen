---
id: cli
title: "OpenScreen 命令行"
sidebar_label: CLI
description: "用 openscreen-cli 列出项目、验证项目文件、检查场景并导出 MP4 或 GIF。"
---

# OpenScreen 命令行

用 openscreen-cli 列出项目、验证项目文件、检查场景并导出 MP4 或 GIF。

## 运行 CLI {#running-the-cli}

示例假定可执行文件位于 `PATH` 中。否则请使用完整路径。在 PowerShell 中进入程序目录后可用 `.\openscreen-cli.exe`。

- Windows · `openscreen-cli.exe`
- macOS · `/Applications/OpenScreen.app/Contents/MacOS/openscreen-cli`
- Linux (`.deb`) · `/usr/bin/openscreen-cli`

## 原生命令行 {#native-cli}

使用 OpenScreen 附带的 `openscreen-cli`。在项目目录中选择尚未使用的输出文件名。导出会在本地渲染已保存的媒体，不会触发语音或数字人生成。

### 项目文件 {#project-files}

将示例路径替换为项目文件夹。使用 `info` 查看文件信息，使用 `validate` 检查结构。`--json` 方便脚本解析结果。

```sh
openscreen-cli projects list --projects-dir "/path/to/projects" --json
openscreen-cli info demo.openscreen --json
openscreen-cli validate demo.openscreen --json
```

## 导出 {#export}

在渲染前，用 `scene` 按目标尺寸和帧率查看合成场景。`export` 使用相同尺寸。MP4 质量可选 `balanced` 或 `high`。

```sh
openscreen-cli scene demo.openscreen --width 1920 --height 1080 --fps 30 --out scene.json
openscreen-cli export demo.openscreen --out demo-01.mp4 --width 1920 --height 1080 --fps 30 --quality high
openscreen-cli export demo.openscreen --out demo-01.gif --fps 15
```

## 显示器、CI 与服务器 {#displays-ci-and-servers}

确保导出设备上有项目、源素材和显卡驱动。录制请使用应用或智能体的录制工具。以下命令会启动本地只读 MCP 服务器。

```sh
openscreen-cli mcp --projects-dir "/path/to/projects"
```

[连接 OpenScreen](./guides/agent-demo.md#connect-openscreen) · [单独导出字幕文件](./captions.md#subtitle-files)
