---
id: cli
title: "OpenScreen 命令列"
sidebar_label: CLI
description: "用 openscreen-cli 列出專案、驗證專案檔、檢查場景並匯出 MP4 或 GIF。"
---

# OpenScreen 命令列

用 openscreen-cli 列出專案、驗證專案檔、檢查場景並匯出 MP4 或 GIF。

## 執行 CLI {#running-the-cli}

範例假設執行檔位於 `PATH` 中。否則請使用完整路徑。在 PowerShell 中進入程式資料夾後可用 `.\openscreen-cli.exe`。

- Windows · `openscreen-cli.exe`
- macOS · `/Applications/OpenScreen.app/Contents/MacOS/openscreen-cli`
- Linux (`.deb`) · `/usr/bin/openscreen-cli`

## 原生命令列 {#native-cli}

使用 OpenScreen 隨附的 `openscreen-cli`。在專案資料夾中選擇尚未使用的輸出檔名。匯出會在本機算繪已儲存的媒體，不會觸發語音或虛擬人像的產生。

### 專案檔案 {#project-files}

將範例路徑換成專案資料夾。使用 `info` 查看檔案資訊，使用 `validate` 檢查結構。`--json` 方便指令碼解析結果。

```sh
openscreen-cli projects list --projects-dir "/path/to/projects" --json
openscreen-cli info demo.openscreen --json
openscreen-cli validate demo.openscreen --json
```

## 匯出 {#export}

在算繪前，用 `scene` 依目標尺寸和影格率查看合成場景。`export` 使用相同尺寸。MP4 品質可選 `balanced` 或 `high`。

```sh
openscreen-cli scene demo.openscreen --width 1920 --height 1080 --fps 30 --out scene.json
openscreen-cli export demo.openscreen --out demo-01.mp4 --width 1920 --height 1080 --fps 30 --quality high
openscreen-cli export demo.openscreen --out demo-01.gif --fps 15
```

## 顯示環境、CI 與伺服器 {#displays-ci-and-servers}

確保匯出裝置上有專案、原始素材和顯示卡驅動程式。錄影請使用應用程式或代理程式的錄影工具。以下指令會啟動本機唯讀 MCP 伺服器。

```sh
openscreen-cli mcp --projects-dir "/path/to/projects"
```

[連接 OpenScreen](./guides/agent-demo.md#connect-openscreen) · [另外匯出字幕檔](./captions.md#subtitle-files)
