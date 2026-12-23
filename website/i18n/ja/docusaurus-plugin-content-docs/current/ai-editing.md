---
id: ai-editing
title: AI 編集
sidebar_position: 8
description: "MCP 経由でエージェントを使う方法や、エディターのチャットにモデルを接続し、変更や音声・アバターの生成を確認する方法を説明します。"
keywords:
  - AI 動画編集
  - LLM 動画編集
  - チャット 動画編集
  - APIキー 持ち込み
  - プライバシー
---

# AI 編集

チャットにはエディターでプロジェクトを開きます。MCP で外部エージェントに編集を任せる前にはプロジェクトを閉じます。

## Claude Code、Codex などの MCP クライアントを使う {#using-claude-code-codex-or-another-mcp-client}

```sh
openscreen-mcp --projects-dir "/path/to/projects"
```

閉じたプロジェクトを `listProjects` と `getProjectSummary` で確認できます。編集するには `--allow-edits` 付きでサーバーを起動し、`createCheckpoint` で復元点を作ります。戻すには `restoreCheckpoint` を使います。

[OpenScreen に接続する](./guides/agent-demo.md#connect-openscreen)

## エージェントに動画全体を作らせる {#letting-an-agent-make-the-whole-video}

エージェントに台本を依頼し、手持ちのツールでアプリを録画してもらうか、録画済みの素材を渡します。有料の生成前に、カット案と `reviewNarration` による音声およびアバターの確認結果を見せてもらいます。

[エージェントでデモを作成](./guides/agent-demo.md) · [音声とアバター](./voice-and-avatar.md) · [CLI](./cli.md)

## プロバイダーを接続する {#connecting-a-provider}

チャット履歴はプロジェクトごとに保存されます。**AI 設定**でプロバイダーとモデルを選び、必要なら API キーを追加します。メッセージや文字起こしなど、チャットが参照したデータがモデルに送られる場合があります。

チャットでは Claude、Gemini、OpenAI などを使えます。ローカルモデルはカスタムプロバイダーを選び、サーバーのアドレスとモデル名を入力します。

## エージェントを使う {#using-the-agent}

> 「共有」をクリックしたらボタンにズームし、リンクが表示されたらウィンドウ全体に戻して。音声はそのままにして。

変更箇所を再生します。エディターで `Ctrl+Z` または `⌘Z` を押すと取り消せます。クリックに基づく自動ズームは AI プロバイダーなしでローカルで動作します。

[カスタムエフェクト](./effects.md) · [翻訳](./captions.md#translation)
