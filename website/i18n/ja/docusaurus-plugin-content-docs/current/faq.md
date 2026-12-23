---
id: faq
title: "よくある質問：ライセンス・プライバシー・リンク"
sidebar_label: よくある質問
description: "OpenScreen のライセンス、オフライン利用、対応環境、任意のサービスとトラブル対処。"
keywords:
  - OpenScreen よくある質問
  - 商用利用 無料
  - MIT ライセンス
  - 透かしなし
  - 画面録画 オフライン
  - OpenScreen 本家
---

# OpenScreen よくある質問

## OpenScreen は商用利用も無料ですか？ {#is-openscreen-free-for-commercial-use}

**はい。** OpenScreen は [MIT ライセンス](https://github.com/getopenscreen/openscreen/blob/main/LICENSE)で公開されています。

- 使用、複製、改変、配布、販売ができます。唯一の条件は、ソフトウェアの複製に著作権表示と許諾表示を含めることです。
- ライセンスの条文が対象とするのはソフトウェアです。このソフトウェアで作った動画については何も定めていません。
- アカウントも、有料プランも、プレミアム機能もありません。

## OpenScreen は透かし（ウォーターマーク）を入れますか？ {#does-openscreen-add-a-watermark}

**いいえ。** MP4 と GIF のエクスポートに透かしは入らず、透かしを消すための有料版もありません。形式については[エクスポート](./export.md)を参照してください。

## OpenScreen はオフラインで使えますか？ {#does-openscreen-work-offline}

録画、編集、書き出しはアカウントなしでローカルで行えます。Whisper はモデルのダウンロード後、端末上で文字起こしを行います。任意のチャット、翻訳、音声生成、リップシンクのオンラインサービスには料金がかかる場合があります。

## どのデータが外部に送られますか？ {#data-sharing}

任意の音声生成機能を使うと、台本と、声を複製する場合は音声サンプルが fal に送信されることがあります。口の動きを同期するときは音声と映像の一部を送ります。これらのサービスは有料の場合があります。エージェントを使うときは、`reviewNarration` で内容を確認してから `generateNarration` で有料の生成処理を承認してください。[エージェントでデモを作成する手順](./guides/agent-demo.md)もご覧ください。

[音声とアバター](./voice-and-avatar.md#review) · [プライバシーポリシー](/privacy/)

## 文字起こしが空なのはなぜですか？ {#empty-transcript}

音声トラックが分かれている場合、Whisper が文字にするのはマイク音声のみです。システム音や追加した音楽は対象外です。読み込んだ動画は元の音声を確認します。移動時は `-voice.wav` と `-system.wav` を動画と一緒に保管してください。

[文字起こしの実行](./captions.md#transcribing)

## 音声生成の費用を事前に確認できますか？ {#check-generation-cost}

**生成…** を開き、リクエストが必要な区間とローカルの結果を再利用できる区間を確認します。確定前にプロバイダーの料金を確認します。エージェントには先に `reviewNarration` の結果を見せてもらいます。

[音声とアバター](./voice-and-avatar.md) · [エージェントでデモを作成](./guides/agent-demo.md)

## OpenScreen はどの OS で動作しますか？ {#which-systems-does-openscreen-run-on}

- **Windows x64** · `.exe` インストーラーまたはポータブル版 `.zip`
- **Apple シリコン搭載の Mac** · `.dmg` またはアプリの `.zip`
- **Linux x86-64** · AppImage、`.deb`、`.tar.gz`

各プラットフォームの手順は[インストール](./installation.md)にあります。

## これは元の OpenScreen プロジェクトですか？ {#is-this-the-original-openscreen-project}

**その後継です。**

- Siddharth Vaddem が OpenScreen を開発し、[元のリポジトリ](https://github.com/siddharthvaddem/openscreen)をアーカイブしました。
- 開発は彼の了承のもと、同じ名前、同じ MIT ライセンスで [getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) に移りました。
- アーカイブされた README は、現在このリポジトリを案内しています。メンテナーは、元のプロジェクトのコアコントリビューターの 1 人である Etienne Lescot です。
- アーカイブされたリポジトリは更新されません。引き継ぎの経緯は [Picking up OpenScreen（英語）](/blog/2026/06/15/picking-up-openscreen/)で説明しています。

## OpenScreen は openscreen.io や openscreen.net と関係がありますか？ {#is-openscreen-related-to-openscreenio-or-openscreennet}

- **openscreen.io：** 関係ありません。openscreen.io は別の製品 Open Screen のサイトで、同サイトは Open Screen を macOS 用の画面録画ソフトとして紹介しています。OpenScreen はこれと提携していません。
- **openscreen.net：** OpenScreen の公式サイトではありません。

## OpenScreen の公式リンクは？ {#what-are-the-official-openscreen-links}

| 内容 | リンク |
|---|---|
| ウェブサイト | [getopenscreen.com](https://getopenscreen.com/) |
| ソースコード、リリース、Issue | [github.com/getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) |
| Discord | [getopenscreen.com/discord](https://getopenscreen.com/discord/) |
| 元のプロジェクト（アーカイブ済み、読み取り専用） | [github.com/siddharthvaddem/openscreen](https://github.com/siddharthvaddem/openscreen) |

バグの報告や機能のリクエストは [GitHub の Issue](https://github.com/getopenscreen/openscreen/issues) にお寄せください。

## OpenScreen にできないことは？ {#what-doesnt-openscreen-do}

- **オンライン共有。** 共有リンク、クラウドストレージ、チームのワークスペース、コメント機能はありません。ファイルはディスク上に残ります。[Loom の代替としての OpenScreen](/alternatives/loom/)を参照してください。
- **ライブ配信。** [OpenScreen と OBS Studio の比較](/compare/openscreen-vs-obs/)を参照してください。
- **モバイル。** モバイルアプリはなく、iOS や Android の画面もキャプチャできません。

## どうやって始めればいいですか？ {#how-do-i-get-started}

1. [ダウンロードページ](/download/)から、お使いのシステム用のインストーラーを入手します。
2. [インストール](./installation.md)の、お使いのプラットフォーム向けの手順に従います。
3. [クイックスタート](./quick-start.md)で、最初の動画を録画、トリム、エクスポートします。
