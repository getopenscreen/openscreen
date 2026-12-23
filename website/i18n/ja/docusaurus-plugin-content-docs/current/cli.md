---
id: cli
title: "OpenScreen のコマンドライン"
sidebar_label: CLI
description: "openscreen-cli でプロジェクトの一覧表示、ファイル検証、シーンの確認、MP4 や GIF の書き出しを行います。"
---

# OpenScreen のコマンドライン

openscreen-cli でプロジェクトの一覧表示、ファイル検証、シーンの確認、MP4 や GIF の書き出しを行います。

## CLI の実行 {#running-the-cli}

例では実行ファイルが `PATH` に含まれていることを想定しています。含まれていない場合はフルパスを指定します。PowerShell では実行ファイルのフォルダーで `.\openscreen-cli.exe` を使います。

- Windows · `openscreen-cli.exe`
- macOS · `/Applications/OpenScreen.app/Contents/MacOS/openscreen-cli`
- Linux (`.deb`) · `/usr/bin/openscreen-cli`

## ネイティブのコマンドライン {#native-cli}

OpenScreen に付属の `openscreen-cli` を使います。プロジェクトのフォルダーで、まだ存在しない出力ファイル名を指定します。書き出しには保存済みのメディアがローカルで使われ、音声やアバターの生成は始まりません。

### プロジェクトファイル {#project-files}

例のパスをプロジェクトフォルダーに置き換えます。`info` でファイル情報を取得し、`validate` で構造を検証します。`--json` を付けるとスクリプトで出力を処理できます。

```sh
openscreen-cli projects list --projects-dir "/path/to/projects" --json
openscreen-cli info demo.openscreen --json
openscreen-cli validate demo.openscreen --json
```

## エクスポート {#export}

`scene` で希望のサイズとフレームレートの構成を確認します。`export` に同じサイズを指定し、MP4 の画質は `balanced` または `high` を選びます。

```sh
openscreen-cli scene demo.openscreen --width 1920 --height 1080 --fps 30 --out scene.json
openscreen-cli export demo.openscreen --out demo-01.mp4 --width 1920 --height 1080 --fps 30 --quality high
openscreen-cli export demo.openscreen --out demo-01.gif --fps 15
```

## ディスプレイ、CI、サーバー {#displays-ci-and-servers}

書き出す端末にプロジェクト、素材、グラフィックスドライバーを用意します。録画にはアプリかエージェントの録画ツールを使います。次のコマンドで読み取り専用のローカル MCP サーバーが起動します。

```sh
openscreen-cli mcp --projects-dir "/path/to/projects"
```

[OpenScreen に接続する](./guides/agent-demo.md#connect-openscreen) · [字幕ファイルを別に保存する](./captions.md#subtitle-files)
