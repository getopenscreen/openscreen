---
id: installation
title: "Windows・macOS・Linux へのインストール"
sidebar_label: インストール
sidebar_position: 2
description: "Windows x64、Apple シリコン搭載 Mac、Linux x86-64 に OpenScreen をインストールし、録画の権限を確認します。"
---

# OpenScreen のインストール（Windows・macOS・Linux）

お使いの環境に合わせて [OpenScreen をダウンロード](/download/)します。更新する場合は、先にプロジェクトと録画をバックアップしてください。

## システム要件 {#system-requirements}

- **Windows x64** · `.exe` インストーラーまたはポータブル版 `.zip`
- **Apple シリコン搭載の Mac** · `.dmg` またはアプリの `.zip`
- **Linux x86-64** · AppImage、`.deb`、`.tar.gz`

## macOS {#macos}

macOS 13 以降の Apple シリコン搭載 Mac で `.dmg` を開き、OpenScreen を「アプリケーション」にドラッグします。必要に応じてマイクやカメラの使用を許可します。

- **macOS 15.2 以降：** 録画する画面やウィンドウは Apple のシステムピッカーで選びます。その選択が同意になるため、**画面収録**の許可は必要ありません。システム音声には、専用の、より範囲の狭い許可である**システムオーディオ録音のみ**が求められます。
- **macOS 13〜15.1：** OpenScreen は独自のソースピッカーを使い、**画面収録**の許可が必要です。この許可はシステム音声にも適用されます。macOS 15.0 と 15.1 では、OpenScreen がシステムのピッカーを使わずに画面へ直接アクセスしてよいかを、macOS がときどき確認します。許可してください。

**アクセシビリティ**の許可は、既定の編集可能なカーソルのモードでカーソルの形状とクリックを記録するために必要です。このモードでは、アクセシビリティを許可していない状態で録画を押すと、許可ウィンドウが開きます。許可してからもう一度録画を押すと、録画が始まります。

## Windows {#windows}

`.exe` インストーラーを実行するか、ポータブル版の `.zip` をすべて展開してから OpenScreen を開きます。画面かウィンドウを選びます。音量計が動かない場合は Windows でデスクトップアプリにマイクの使用が許可されているか確認してください。

## Linux {#linux}

`.deb` をパッケージマネージャーで開く、AppImage に実行権限を与える、または `.tar.gz` を展開して付属のランチャーを実行します。Wayland では PipeWire と画面共有ポータルが動作していることを確認します。

### Wayland でのマウスクリック {#mouse-clicks-on-wayland}

Wayland には入力イベント用のポータルがないため、OpenScreen は代わりに、カーネルの evdev インターフェース（`/dev/input/event*`）から左ボタンの押下を直接読み取ります。これらのデバイスノードは、既定では `root:input` に制限されています。そのため、録画でクリックを通常のカーソル移動と区別できるのは、ユーザーにこれらを読み取る権限がある場合だけです。

この権限がなくても何も壊れません。録画はこれまでとまったく同じように動作し、カーソルのサンプルがすべて移動として記録されるだけです。

読み取る範囲は意図的に狭くしています。クリックのキャプチャに使うのは左ボタンの押下（`BTN_LEFT`）だけで、それ以外のイベントはすべて無視するため、キー入力が記録されることはありません。権限がある環境でもこの読み取りを完全にオフにするには、OpenScreen を起動する環境で `OPENSCREEN_DISABLE_CLICK_CAPTURE=1` を設定してください。

#### 推奨：udev ルール（最小権限） {#recommended-udev-rule-least-privilege}

systemd-logind がローカルデスクトップのシート（seat）を管理しているシステムでは、そのシートへのアクセス（`TAG+="uaccess"`）をポインティングデバイス（マウスとタッチパッド）だけに与え、キーボードを明示的に除外するほうが安全です。これには udev の `uaccess` サポートが必要です。アクセスできるのはシートに現在ログインしているアクティブなユーザーだけになり、キーボードは公開されません。

1. udev ルールファイル `/etc/udev/rules.d/70-openscreen-mouse.rules` を作成します（systemd のシート用ルールより前に実行されるよう、`70-` という接頭辞が重要です）。

```bash
sudo tee /etc/udev/rules.d/70-openscreen-mouse.rules << 'EOF'
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_MOUSE}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_TOUCHPAD}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
EOF
```

2. ルールを再読み込みして適用します。

```bash
sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=input
```

ユーザーがマウスの evdev ノードにアクセスできること（例：`user:<ユーザー名>:rw-`）は、次のコマンドで確認できます。

```bash
getfacl /dev/input/event*
```

## プラットフォームごとの違い {#platform-differences}

OpenScreen は OS の録画機能を使い、プレビューと書き出しを GPU で描画します。利用できるエンコーダーは機器とドライバーによって異なります。

| | macOS | Windows | Linux |
|---|---|---|---|
| キャプチャの仕組み | ScreenCaptureKit | Windows Graphics Capture | PipeWire |
| カスタムカーソル / クリックエフェクト | ✅ クリックとカーソルの形状にはアクセシビリティの権限が必要 | ✅ | ✅ Wayland で対応。クリックのキャプチャにはマウスの evdev デバイスへのアクセス権が必要（[詳細](#mouse-clicks-on-wayland)） |
| システム音声 | 設定不要で動作。macOS 15.2 以降では専用の許可の確認あり。それより前のバージョンでは画面収録の許可に含まれる | 設定不要で動作 | サウンドサーバーとして PipeWire が必要（Ubuntu 22.10 以降、Fedora 34 以降では既定） |
| MP4 エクスポート | ✅ | ✅ | ✅ GPU スタックが対応していれば VAAPI 経由で H.264 を GPU でエンコード（下の注記を参照）、それ以外はソフトウェア。 |
| GIF エクスポート | ✅ | ✅ | ✅ |

:::note Linux での MP4 エクスポート
ライブプレビューと MP4 エクスポートを担う GPU コンポジターには、3 つのバックエンド（Windows では Direct3D 11、macOS では Metal、Linux では wgpu/WGSL）があり、3 つのビルドすべてに含まれています。Linux では、GPU ドライバーが VAAPI に対応し、*かつ* Vulkan デバイスがフレームを dmabuf として受け渡せる（`VK_KHR_external_memory_fd` と `VK_EXT_external_memory_dma_buf`）場合、H.264 エクスポートは合成した各フレームを CPU へコピーせずに `h264_vaapi` に渡します。そのどれかが欠けている場合（レンダーノードがない、ドライバーが VAAPI に対応していない、Vulkan デバイスがこれらの拡張に対応していない）、エクスポートはソフトウェアエンコーダーにフォールバックし、時間が長くかかるだけで、ほかには何も変わりません。
:::

次は、[クイックスタート](./quick-start.md)で最初の録画の手順を説明します。
