---
id: installation
title: 在 Windows、macOS 與 Linux 上安裝 OpenScreen
sidebar_label: 安裝
sidebar_position: 2
description: "在 Windows x64、搭載 Apple 晶片的 Mac 或 Linux x86-64 安裝 OpenScreen 並檢查錄影權限。"
---

# 在 Windows、macOS 與 Linux 上安裝 OpenScreen

[下載適用於你系統的 OpenScreen](/download/)。如果要升級，請先備份專案和錄影檔。

## 系統需求 {#system-requirements}

- **Windows x64** · `.exe` 安裝程式或 `.zip` 免安裝版
- **搭載 Apple 晶片的 Mac** · `.dmg` 或 `.zip` 應用程式封裝檔
- **Linux x86-64** · AppImage、`.deb` 或 `.tar.gz`

## macOS {#macos}

在執行 macOS 13 或以上版本且搭載 Apple 晶片的 Mac 上，開啟 `.dmg` 並將 OpenScreen 拖入「應用程式」。視需要允許使用麥克風和攝影機。

- **macOS 15.2 及更新版本：** 你會在 Apple 的系統選擇器中選擇要錄製的螢幕或視窗，這個選擇本身就代表你的同意，因此不需要 **螢幕錄製** 權限。系統音訊則需要它專屬、範圍更小的權限：**僅限系統錄音**。
- **macOS 13 到 15.1：** OpenScreen 使用自己的來源選擇器，需要 **螢幕錄製** 權限，這項權限也涵蓋系統音訊。在 macOS 15.0 與 15.1 上，macOS 還會不時詢問是否允許 OpenScreen 不透過系統選擇器直接取用螢幕：請允許。

**輔助使用** 是預設的可編輯游標記錄游標形狀與點擊時所需要的：在這個模式下，若沒有這項權限就按下錄製，會開啟權限視窗；授予權限後再按一次錄製，錄影就會開始。

## Windows {#windows}

執行 `.exe` 安裝程式或完整解壓縮可攜版 `.zip`，再開啟 OpenScreen。選擇視窗或螢幕。如果音量表沒有反應，請確認 Windows 允許桌面應用程式使用麥克風。

## Linux {#linux}

用套件管理員開啟 `.deb`，或為 AppImage 加上執行權限，也可以解壓縮 `.tar.gz` 再執行內附的啟動程式。使用 Wayland 時，請確認 PipeWire 和桌面的螢幕分享入口服務正在執行。

### Wayland 上的滑鼠點擊 {#mouse-clicks-on-wayland}

Wayland 沒有提供輸入事件的 portal，因此 OpenScreen 改為直接從核心的 evdev 介面（`/dev/input/event*`）讀取左鍵按下的事件。這些裝置節點預設僅限 `root:input` 存取，所以只有在你的使用者擁有它們的讀取權限時，錄影才能分辨點擊與一般的游標移動。

沒有這項權限也不會出問題：錄影的運作與先前完全相同，每個游標取樣都只會被記錄為移動。

讀取範圍刻意限縮：點擊擷取只使用滑鼠左鍵按下的事件（`BTN_LEFT`），其他事件一律忽略，因此絕不會記錄鍵盤輸入。即使在已有權限的環境中，若要完全關閉這個讀取功能，請在啟動 OpenScreen 的環境中設定 `OPENSCREEN_DISABLE_CLICK_CAPTURE=1`。

#### 建議：udev 規則（最小權限） {#recommended-udev-rule-least-privilege}

在由 systemd-logind 管理本機桌面座位（seat）的系統上，較安全的做法是只把該座位的存取權限（`TAG+="uaccess"`）授予指標裝置（滑鼠與觸控板），並明確排除鍵盤。這需要 udev 支援 `uaccess`，如此一來只有目前登入且處於作用中狀態的座位使用者才能存取，也不會暴露你的鍵盤：

1. 在 `/etc/udev/rules.d/70-openscreen-mouse.rules` 建立 udev 規則檔（`70-` 前綴很重要，它讓規則在 systemd 的座位規則之前執行）：

```bash
sudo tee /etc/udev/rules.d/70-openscreen-mouse.rules << 'EOF'
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_MOUSE}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_TOUCHPAD}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
EOF
```

2. 重新載入並套用規則：

```bash
sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=input
```

可以用下列指令確認你的使用者能存取滑鼠的 evdev 節點（例如 `user:<你的使用者名稱>:rw-`）：

```bash
getfacl /dev/input/event*
```

## 平台差異 {#platform-differences}

OpenScreen 使用系統原生擷取功能，以 GPU 算繪預覽和匯出畫面。編碼器取決於硬體和驅動程式。

| | macOS | Windows | Linux |
|---|---|---|---|
| 擷取管線 | ScreenCaptureKit | Windows Graphics Capture | PipeWire |
| 自訂游標／點擊效果 | ✅，點擊與游標形狀需要「輔助使用」權限 | ✅ | ✅ 支援 Wayland，點擊擷取需要滑鼠 evdev 裝置的存取權限（[詳細說明](#mouse-clicks-on-wayland)） |
| 系統音訊 | 開箱即用；macOS 15.2 以上會出現它專屬的權限提示，較舊的版本則由「螢幕錄製」權限涵蓋 | 開箱即用 | 需要以 PipeWire 作為音效伺服器（Ubuntu 22.10 以上、Fedora 34 以上的預設） |
| MP4 匯出 | ✅ | ✅ | ✅，GPU 堆疊允許時，H.264 會透過 VAAPI 在 GPU 上編碼（見下方說明），否則使用軟體編碼 |
| GIF 匯出 | ✅ | ✅ | ✅ |

:::note Linux 上的 MP4 匯出
負責即時預覽與 MP4 匯出的 GPU 合成器有三種後端（Windows 上是 Direct3D 11，macOS 上是 Metal，Linux 上是 wgpu/WGSL），三個版本都內建。在 Linux 上，當 GPU 驅動程式提供 VAAPI，*而且* Vulkan 裝置能以 dmabuf 形式交出影格（`VK_KHR_external_memory_fd` 與 `VK_EXT_external_memory_dma_buf`）時，H.264 匯出會把每個合成完成的影格直接交給 `h264_vaapi`，不經過 CPU 複製。只要缺少其中任何一項（沒有算繪節點、驅動程式不支援 VAAPI、Vulkan 裝置沒有這些擴充功能），匯出就會改用軟體編碼器，只是花的時間比較長，其他都不變。
:::

下一步：[快速入門](./quick-start.md)會帶你完成第一次錄影。
