---
id: agent-demo
title: エージェントと製品デモを作成する
sidebar_label: エージェントでデモを作成
description: "OpenScreen でエージェントと台本を作り、音声とアバターを加えて MP4 に書き出す方法を紹介します。"
---

# エージェントと製品デモを作成する

視聴者が自分で試せる操作を 1 つ選びましょう。トップページの動画では、写真からカラーパレットを作って共有します。[自分でデモを録画](./product-demo-video.md)して編集から始めることもできます。

## エージェントに依頼する {#give-your-agent-a-brief}

> デモ用のワークスペースで Nuance を開いてください。写真をドロップして、色を 1 つ調整し、共有リンクをコピーする手順を見せたいです。3 カットの台本を作って操作を録画し、私の声とアバターを追加してください。説明に合わせて操作箇所を拡大してください。有料の生成処理の前に送信内容を見せて、私の承認を待ってください。完成した動画は 1080p の MP4 でローカルに保存してください。

## OpenScreen に接続する {#connect-openscreen}

エージェントの MCP 設定で、実行ファイル `openscreen-mcp`（Windows では `openscreen-mcp.exe`）をローカルの stdio サーバーとして追加します。例のパスはプロジェクトフォルダーの絶対パスに置き換えてください。読み取り専用にするには `--allow-edits` を省きます。

```sh
openscreen-mcp --projects-dir "/path/to/projects" --allow-edits
```

アプリの操作と画面録画には、エージェント側に別途ツールが必要です。録画済みの動画も取り込めます。エディターでプロジェクトを閉じ、元のファイルは移動せずに残してください。

有料のリクエストには、単独で起動した stdio サーバーが起動環境から `FAL_KEY` または `FAL_API_KEY` を読み込みます。デスクトップアプリは保存済みのキーを使えます。キーはプロンプトやツールの引数に含めないでください。再接続後は編集前にチェックポイントを作り直します。

## 録画から MP4 の書き出しまで {#from-recording-to-mp4}

1. **編集の準備。** エージェントに `createProject` でプロジェクトを作成し、`createCheckpoint` で復元ポイントを保存してから、`importRecording` で録画を取り込むよう依頼します。音声がある場合、`transcribeClip` でインストール済みの Whisper モデルを使い、ローカルで文字起こしできます。

2. **台本を編集する。** `getNarration` で得た `revision` を `editNarration` の `expectedRevision` に渡します。`write` の `overtype` は既存の時間を使い、`insert` は映像を静止させます。現在のプロジェクト ID とリビジョンで冒頭の一文をプレビューします。

    ```json
    {
      "projectId": "demo",
      "expectedRevision": "<revision>",
      "preview": true,
      "edit": {
        "op": "write",
        "mode": "insert",
        "target": {
          "start": 0,
          "end": 0
        },
        "text": "Let's turn a photo into a palette."
      }
    }
    ```

    保存するには `preview` を外します。更新後の位置を読み直し、`setMedia` で区間の音声とカメラを指定します。元の音声を残す場合は `voice: false` と `camera: true` を設定します。

3. **アバターの選択。** カメラを固定し、正面を向いて撮影します。今回のリクエストの `avatarReference.videoSamplePath` に MP4 の絶対パスを指定します。声の複製には WAV も追加できます。顔や声を再現するときは本人の同意を得てください。

4. **処理内容を確認する。** `reviewNarration` をローカルで実行し、不足している設定、キャッシュ、`paid`、選択されたサンプルを確認します。`generateNarration` に同じ参照と最新の `reviewId` を渡します。明示的な承認後にのみ `allowPaid: true` を指定します。台本やファイルが変わったら確認し直します。[fal に送信される内容](../voice-and-avatar.md#review)。

    `ready` が `false` の場合は `setup` の案内に従い、確認し直します。`avatarReference` を指定した場合は `videoUsed` と `voiceSampleUsed` でサンプルが選ばれたかを確認できます。

5. **仕上がりの確認。** `validateDocument`、`exportVideo` の順に実行します。話の間やズーム開始時の表情を確認し、カメラ映像だけを直すときは音声をそのまま残します。`outputPath` に新しい `.mp4` ファイルの絶対パスを指定します。書き出しにはプロジェクト内にあるメディアだけが使われます。

:::note
ローカルの MP4（最大 128 MiB）と、必要なら `avatarReference.voiceSamplePath` に WAV（最大 16 MiB）を絶対パスで指定します。それぞれ 1～60 秒です。使用できるウェブカメラ映像が優先されます。リップシンクに使う映像は区間ごとに最大 8 秒なので、長い文では動きが繰り返されることがあります。
:::
