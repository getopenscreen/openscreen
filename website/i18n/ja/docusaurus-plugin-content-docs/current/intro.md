---
id: intro
title: "ドキュメント：導入・録画・編集・エクスポート"
sidebar_label: 概要
sidebar_position: 1
description: "MIT ライセンスの画面録画・編集ソフト OpenScreen のドキュメント。インストール方法と、Windows・macOS・Linux での録画、編集、字幕、エクスポートの手順を解説します。"
keywords:
  - 画面録画ソフト
  - 画面録画 オープンソース
  - 画面録画 無料
  - 動画編集ソフト
  - OpenScreen 使い方
  - Windows
  - macOS
  - Linux
---

# OpenScreen ドキュメント：インストール、録画、編集、エクスポート

OpenScreen は Windows、macOS、Linux で使える無料のオープンソースの画面録画・動画編集アプリです。デモは自分で録画することも、エージェントに任せることもできます。どちらの場合も同じプロジェクトをエディターで開き、カットや声、カメラの構図を調整できます。

[インストール](./installation.md) · [クイックスタート](./quick-start.md) · [エージェントでデモを作成](./guides/agent-demo.md)

## できること {#what-you-can-do}

- 特定のウィンドウや画面全体を、システム音声、マイク、ウェブカメラとともに[録画](./recording.md)できます。録画はフローティング HUD からも、エディター自体からも開始できます。
- 複数のソースからプロジェクトを組み立てられます。1 本のタイムライン上で[クリップのインポート、トリム、クロップ、並べ替え](./media-library.md)ができます。
- [レイアウトの変更](./editing-timeline.md#layout-regions)
- [文字起こしを編集](./captions.md#transcript-editing)して字幕を直したり、一文をカットしたり、説明を加える間だけ映像を静止させたりできます。
- [音声とアバター](./voice-and-avatar.md)
- 必要なら自分の LLM キーを接続して、[チャットで編集](./ai-editing.md)できます。この機能は既定でオフで、必須ではありません。
- [エージェントとデモを作成](./guides/agent-demo.md)し、台本の作成から自分の声やアバターの追加、書き出しまで進められます。
- MP4（720p/1080p/Source、H.264）やアニメーション GIF に[エクスポート](./export.md)できます。

録画、編集、書き出しはアカウントなしでローカルで行えます。Whisper はモデルのダウンロード後、端末上で文字起こしを行います。任意のチャット、翻訳、音声生成、リップシンクのオンラインサービスには料金がかかる場合があります。

## プロジェクト概要 {#project-facts}

| | |
|---|---|
| **ライセンス** | MIT（個人でも商用でも無料で利用可能） |
| **プラットフォーム** | Windows x64、Apple シリコン搭載の Mac、Linux x86-64 · [OpenScreen をインストールする](./installation.md) |

## 公式リンク {#official-links}

| | |
|---|---|
| **ウェブサイト** | [getopenscreen.com](https://getopenscreen.com/) |
| **ソースコード、リリース、Issue** | [github.com/getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) |
| **Discord** | [getopenscreen.com/discord](https://getopenscreen.com/discord/) |

[よくある質問](./faq.md) · [CLI](./cli.md) · [GitHub](https://github.com/getopenscreen/openscreen/issues)
