---
id: installation
title: "Windows・macOS・Linux へのインストール"
sidebar_label: インストール
sidebar_position: 2
description: "OpenScreen を Microsoft Store や winget、公証済みの macOS 用 .dmg、Linux 用の .deb・.rpm・.pacman・AppImage・Nix でインストールする方法と、システム要件を解説します。"
keywords:
  - 画面録画ソフト インストール
  - OpenScreen ダウンロード
  - Microsoft Store
  - winget
  - macOS dmg
  - Windows インストーラー
  - Linux deb
  - Fedora rpm
  - AppImage
  - Nix flake
---

# OpenScreen のインストール（Windows・macOS・Linux）

Windows では [Microsoft Store](#windows) からのインストールをおすすめします。それ以外のプラットフォームでは、[ダウンロードページ](/download/)または [GitHub Releases](https://github.com/getopenscreen/openscreen/releases) から、お使いのプラットフォーム向けの最新のインストーラーをダウンロードしてください。

## システム要件 {#system-requirements}

| | 最小 | 推奨 |
|---|---|---|
| **Windows** | Windows 10 バージョン 1903（ビルド 18362）以降、x64（スタンドアロンの `.exe` なら ARM64 も可）、Intel 第 8 世代 / AMD Ryzen 2000 シリーズ以降。ネイティブキャプチャには Windows 10 バージョン 2004（ビルド 19041）以降が必要で、それより古いビルドでは[ブラウザーキャプチャへのフォールバック](#platform-differences)で録画します | Windows 11、Intel 第 12 世代 / AMD Ryzen 4000 シリーズ以降 |
| **macOS** | macOS 13（Ventura）。キャプチャに使う ScreenCaptureKit の要件です。マイクの録音には macOS 15 以降が必要です | macOS 15.2 以降 |
| **Linux** | x64。録画には `xdg-desktop-portal` と PipeWire が必要です。ネイティブのキャプチャヘルパーはこれらを経由し、そこで失敗するとエラーとして報告されます。[ブラウザーキャプチャへのフォールバック](#platform-differences)に切り替わるのは、ビルドにヘルパー自体が含まれていない場合だけです。システム音声には、さらにサウンドサーバーとして PipeWire が必要です（[Ubuntu 22.10 以降](https://discourse.ubuntu.com/t/kinetic-kudu-release-notes/27976)と [Fedora 34 以降](https://fedoraproject.org/wiki/Changes/DefaultPipeWire)では既定）。Wayland でマウスのクリックを記録するには、ユーザーがマウスの evdev デバイスを読み取れる必要があります。[Wayland でのマウスクリック](#mouse-clicks-on-wayland)を参照してください | 同じ構成を最新の状態に保ったもの |
| **RAM** | 8 GB | 16 GB |

:::note Windows の古い内蔵グラフィックス
おおむね第 8 世代 Intel（または同等の AMD Ryzen 2000 シリーズ）より古い内蔵グラフィックスを搭載したマシンでも、インストールはブロックされません。ただし一部の環境には既知のドライバーの安定性の問題があり、録画の停止と保存に失敗することがあります（[#460](https://github.com/getopenscreen/openscreen/issues/460) を参照）。この問題が起きた場合は、失敗の直後に（次の録画を始める前に）トレイアイコンか**ヘルプ → 診断情報を保存**を開き、保存されたファイルをバグ報告に添付してください。
:::

## macOS {#macos}

[Releases](https://github.com/getopenscreen/openscreen/releases) から `.dmg` インストーラーをダウンロードし、OpenScreen を「アプリケーション」フォルダーにドラッグします。1.9.0 以降のビルドは Developer ID 証明書で署名され、Apple の公証を受けています。そのため Gatekeeper にブロックされず、ターミナルでの操作も必要ありません。

初めて起動すると、OpenScreen は使用するすべての権限を一覧にした許可ウィンドウを表示します。それぞれに許可するためのボタンがあります。このウィンドウは、メニューバーの OpenScreen アイコンにある **アクセス許可…** からいつでも開き直せます。macOS が求める許可は、バージョンによって異なります。

- **macOS 15.2 以降：** 録画する画面やウィンドウは Apple のシステムピッカーで選びます。その選択が同意になるため、**画面収録**の許可は必要ありません。システム音声には、専用の、より範囲の狭い許可である**システムオーディオ録音のみ**が求められます。
- **macOS 13〜15.1：** OpenScreen は独自のソースピッカーを使い、**画面収録**の許可が必要です。この許可はシステム音声にも適用されます。macOS 15.0 と 15.1 では、OpenScreen がシステムのピッカーを使わずに画面へ直接アクセスしてよいかを、macOS がときどき確認します。許可してください。

**アクセシビリティ**の許可は、既定の編集可能なカーソルのモードでカーソルの形状とクリックを記録するために必要です。このモードでは、アクセシビリティを許可していない状態で録画を押すと、許可ウィンドウが開きます。許可してからもう一度録画を押すと、録画が始まります。

:::tip 1.9.0 より前のバージョンからアップグレードする場合
それらのビルドは Developer ID 証明書で署名されていませんでした。macOS は画面収録とアクセシビリティの許可をアプリの署名に結び付けているため、新しいビルドが同じアプリだと判断できず、古いビルドに与えた許可は引き継がれません。許可したあとも新しいバージョンで録画できない場合は、システム設定で両方の権限から OpenScreen の項目を削除し、アプリを起動し直して、改めて許可してください。
:::

## Windows {#windows}

**推奨：Microsoft Store。** [Microsoft Store で OpenScreen を入手する](https://apps.microsoft.com/detail/9MXQ1HQJL5G5?cid=website)か、ターミナルから同じパッケージをインストールします。

```powershell
winget install --source msstore OpenScreen
```

Store のパッケージは認定の過程で Microsoft が署名するため、セキュリティの警告なしでインストールでき、Store が最新の状態に保ちます。

**別の方法：スタンドアロンのインストーラー。** Store を使えない場合（Windows LTSC、制限の厳しい業務用マシン、オフラインでのインストール、特定の古いバージョンが必要な場合など）は、[Releases](https://github.com/getopenscreen/openscreen/releases) から `.exe`（x64 または ARM64。Store のパッケージは x64）をダウンロードして実行してください。

:::note .exe での SmartScreen の警告
`.exe` はコード署名されていないため、Windows SmartScreen が **Windows によって PC が保護されました** と表示し、発行元が不明であると報告します。続行するには、**詳細情報 → 実行**を選んでください。`.exe` は必ず Releases ページからダウンロードしてください。署名済みのパッケージが必要な場合は、Store 版を使ってください。
:::

## Linux {#linux}

リリースごとに 4 種類の x64 パッケージを公開しています。お使いのディストリビューションに合うものを選んでください。aarch64 では、ソースからビルドする下記の Nix flake を使ってください。

**Debian / Ubuntu / Pop!_OS**
```bash
sudo apt install ./Openscreen-Linux-*.deb
```

**Fedora / RHEL / CentOS**
```bash
sudo dnf install ./Openscreen-Linux-*.rpm
```

**Arch / Manjaro**
```bash
sudo pacman -U Openscreen-Linux-*.pacman
```

**すべてのディストリビューション（AppImage）**
```bash
chmod +x Openscreen-Linux-*.AppImage
./Openscreen-Linux-*.AppImage
```

AppImage がサンドボックスのエラーで起動しない場合：
```bash
./Openscreen-Linux-*.AppImage --no-sandbox
```

**NixOS / Nix（flake）**

インストールせずに試す：
```bash
nix run github:getopenscreen/openscreen
```

ユーザープロファイルにインストールする：
```bash
nix profile install github:getopenscreen/openscreen
```

NixOS のシステムモジュールとして使う：
```nix
{
  inputs.openscreen.url = "github:getopenscreen/openscreen";

  outputs = { nixpkgs, openscreen, ... }: {
    nixosConfigurations.<host> = nixpkgs.lib.nixosSystem {
      modules = [
        openscreen.nixosModules.default
        { programs.openscreen.enable = true; }
      ];
    };
  };
}
```

Home Manager を使っている場合は、`openscreen.homeManagerModules.default` を同じ `programs.openscreen.enable = true;` とともに使えます。

デスクトップ環境によっては、画面録画の権限を許可する必要があります。

### Wayland でのマウスクリック {#mouse-clicks-on-wayland}

Wayland には入力イベント用のポータルがないため、OpenScreen は代わりに、カーネルの evdev インターフェース（`/dev/input/event*`）から左ボタンの押下と解放を直接読み取ります。これらのデバイスノードは、既定では `root:input` に制限されています。そのため、録画でクリックを通常のカーソル移動と区別できるのは、ユーザーにこれらを読み取る権限がある場合だけです。

この権限がなくても何も壊れません。録画はこれまでとまったく同じように動作し、カーソルのサンプルがすべて移動として記録されるだけです。

読み取る範囲は意図的に狭くしています。クリックのキャプチャに使うのは左ボタンの押下と解放（`BTN_LEFT`）だけで、それ以外のイベントはすべて無視するため、キー入力が記録されることはありません。権限がある環境でもこの読み取りを完全にオフにするには、OpenScreen を起動する環境で `OPENSCREEN_DISABLE_CLICK_CAPTURE=1` を設定してください。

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

#### 代替手段：`input` グループ {#alternative-input-group}

代わりに、ユーザーを `input` グループに追加することもできます。

```bash
sudo usermod -aG input $USER
```

新しいグループを有効にするには、いったんログアウトしてから再ログインしてください。

:::caution セキュリティ上の注意
ユーザーを `input` グループに追加すると、そのユーザーアカウントで動くすべてのプログラムが、キーボードを含むシステム上の**すべての**入力デバイスを読み取れるようになります。どのプログラムでもキー入力を記録できてしまうということです。代わりに上記の udev ルールを使うことをおすすめします。
:::

**タッチパッド：** 記録されるのは物理的なクリック（パッドを沈み込むまで押す操作）だけです。**タップによるクリックは記録されません。** タップはコンポジターの入力スタック（libinput）が自身のために合成するもので、OpenScreen が読み取るカーネルデバイスには書き戻されないため、evdev の層には何も現れないからです。マウスや、タップによるクリックをオフにしたタッチパッドなら、すべてのクリックが記録されます。

## プラットフォームごとの違い {#platform-differences}

編集ツールはどのプラットフォームでも同じです（ズーム、背景、クロップ・トリム・再生速度、注釈、文字起こし、字幕、プロジェクト）。すべてのエクスポート形式がすべてのプラットフォームで使えます。違うのは**キャプチャ**と、Linux の MP4 エクスポートで使えるエンコーダーです。

| | macOS | Windows | Linux |
|---|---|---|---|
| キャプチャの仕組み | ネイティブ（ScreenCaptureKit） | ビルド 19041 以降はネイティブ（Windows Graphics Capture）。それより古いビルドやヘルパーがない場合はブラウザーにフォールバック | ネイティブ（ScreenCast ポータル経由の PipeWire）。ヘルパーがない場合はブラウザーにフォールバックし、ハードウェアエンコードとカーソルテレメトリは使えなくなる |
| カスタムカーソル / クリックエフェクト | ✅ クリックとカーソルの形状にはアクセシビリティの権限が必要 | ✅ | ✅ Wayland で対応。クリックのキャプチャにはマウスの evdev デバイスへのアクセス権が必要（[詳細](#mouse-clicks-on-wayland)） |
| ウェブカメラ | ブラウザーでキャプチャし、別ファイルとして保存（PiP としても引き続き使用可能） | ネイティブでキャプチャし、別ファイルとして保存 | ブラウザーでキャプチャし、別ファイルとして保存（PiP としても引き続き使用可能） |
| システム音声 | 設定不要で動作。macOS 15.2 以降では専用の許可の確認あり。それより前のバージョンでは画面収録の許可に含まれる | 設定不要で動作 | サウンドサーバーとして PipeWire が必要（Ubuntu 22.10 以降、Fedora 34 以降では既定） |
| MP4 エクスポート | ✅ | ✅ | ✅ GPU スタックが対応していれば VAAPI 経由で H.264 を GPU でエンコード（下の注記を参照）、それ以外はソフトウェア。 |
| GIF エクスポート | ✅ | ✅ | ✅ |
| 端末上での文字起こし | Metal（Apple Silicon）/ CPU | Vulkan / CPU | Vulkan / CPU |

:::note Linux での MP4 エクスポート
ライブプレビューと MP4 エクスポートを担う GPU コンポジターには、3 つのバックエンド（Windows では Direct3D 11、macOS では Metal、Linux では wgpu/WGSL）があり、3 つのビルドすべてに含まれています。Linux では、GPU ドライバーが VAAPI に対応し、*かつ* Vulkan デバイスがフレームを dmabuf として受け渡せる（`VK_KHR_external_memory_fd` と `VK_EXT_external_memory_dma_buf`）場合、H.264 エクスポートは合成した各フレームを CPU へコピーせずに `h264_vaapi` に渡します。そのどれかが欠けている場合（レンダーノードがない、ドライバーが VAAPI に対応していない、Vulkan デバイスがこれらの拡張に対応していない）、エクスポートはソフトウェアエンコーダーにフォールバックし、時間が長くかかるだけで、ほかには何も変わりません。
:::

各 OS で OpenScreen ができること、そしてほかのツールのほうが適している場合については、[Windows](/screen-recorder-windows/)、[Mac](/screen-recorder-mac/)、[Linux](/screen-recorder-linux/) の各ページにまとめています。

次は、[クイックスタート](./quick-start.md)で最初の録画の手順を説明します。
