---
id: installation
title: 在 Windows、macOS 和 Linux 上安装 OpenScreen
sidebar_label: 安装
sidebar_position: 2
description: "在 Windows x64、搭载 Apple 芯片的 Mac 或 Linux x86-64 上安装 OpenScreen 并检查录制权限。"
---

# 在 Windows、macOS 和 Linux 上安装 OpenScreen

[下载适用于你系统的 OpenScreen](/download/)。如果要升级，请先备份项目和录制文件。

## 系统要求 {#system-requirements}

- **Windows x64** · `.exe` 安装程序或 `.zip` 便携版
- **搭载 Apple 芯片的 Mac** · `.dmg` 或 `.zip` 应用包
- **Linux x86-64** · AppImage、`.deb` 或 `.tar.gz`

## macOS {#macos}

在运行 macOS 13 或更高版本且搭载 Apple 芯片的 Mac 上，打开 `.dmg` 并将 OpenScreen 拖入“应用程序”。按需授予麦克风和摄像头权限。

- **macOS 15.2 及更高版本：** 你在 Apple 的系统选择器中选择要录制的屏幕或窗口，这一选择本身就是你的同意，因此不需要**屏幕录制**权限。系统音频需要它自己的、范围更小的权限：**仅系统录音**。
- **macOS 13 到 15.1：** OpenScreen 使用自己的来源选择器，需要**屏幕录制**权限，这项权限也涵盖系统音频。在 macOS 15.0 和 15.1 上，macOS 还会不时询问是否允许 OpenScreen 不通过系统选择器直接访问屏幕：请允许。

默认的可编辑光标需要**辅助功能**权限，才能记录光标形状和点击：在该模式下，如果没有这项权限就按下录制，会打开权限窗口；授予权限后再次按下录制，录制就会开始。

## Windows {#windows}

运行 `.exe` 安装程序或完整解压便携版 `.zip` 后打开 OpenScreen。选择窗口或显示器。如果音量表没有反应，请检查 Windows 是否允许桌面应用使用麦克风。

## Linux {#linux}

用软件包管理器打开 `.deb`，或为 AppImage 添加执行权限，也可以解压 `.tar.gz` 并运行内含的启动程序。使用 Wayland 时，请确认 PipeWire 和桌面屏幕共享门户正在运行。

### Wayland 上的鼠标点击 {#mouse-clicks-on-wayland}

Wayland 没有提供输入事件的门户，因此 OpenScreen 改为直接从内核的 evdev 接口（`/dev/input/event*`）读取左键按下事件。这些设备节点默认仅限 `root:input` 访问，所以只有当你的用户拥有它们的读取权限时，录制才能把点击和普通的光标移动区分开。

没有这项权限也不会出问题：录制的效果和以前完全一样，只是每个光标采样都会记录为移动。

读取范围被刻意限定得很窄：点击采集只使用鼠标左键按下事件（`BTN_LEFT`），其他事件一律忽略，因此绝不会记录键盘按键。如果即使有权限也要完全关闭这个读取功能，请在启动 OpenScreen 的环境中设置 `OPENSCREEN_DISABLE_CLICK_CAPTURE=1`。

#### 推荐：udev 规则（最小权限） {#recommended-udev-rule-least-privilege}

在由 systemd-logind 管理本地桌面座席（seat）的系统上，更安全的做法是只把该座席的访问权限（`TAG+="uaccess"`）授予指针设备（鼠标和触控板），并明确排除键盘。这需要 udev 支持 `uaccess`，这样只有当前登录且处于活动状态的座席用户才能访问，也不会暴露你的键盘：

1. 在 `/etc/udev/rules.d/70-openscreen-mouse.rules` 创建 udev 规则文件（`70-` 前缀很重要，它让规则在 systemd 的座席规则之前运行）：

```bash
sudo tee /etc/udev/rules.d/70-openscreen-mouse.rules << 'EOF'
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_MOUSE}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_TOUCHPAD}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
EOF
```

2. 重新加载并应用规则：

```bash
sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=input
```

可以用以下命令确认你的用户能访问鼠标的 evdev 节点（例如 `user:<你的用户名>:rw-`）：

```bash
getfacl /dev/input/event*
```

## 平台差异 {#platform-differences}

OpenScreen 使用系统原生录制功能，并在 GPU 上渲染预览和导出画面。编码器取决于硬件和驱动程序。

| | macOS | Windows | Linux |
|---|---|---|---|
| 采集管线 | ScreenCaptureKit | Windows Graphics Capture | PipeWire |
| 自定义光标 / 点击效果 | ✅：点击和光标形状需要“辅助功能”权限 | ✅ | ✅ Wayland 上可用：点击采集需要鼠标 evdev 设备的访问权限（[详情](#mouse-clicks-on-wayland)） |
| 系统音频 | 开箱即用；macOS 15.2+ 会弹出它自己的权限提示，更早的版本由“屏幕录制”权限涵盖 | 开箱即用 | 需要以 PipeWire 作为声音服务器（Ubuntu 22.10+、Fedora 34+ 的默认设置） |
| MP4 导出 | ✅ | ✅ | ✅：GPU 栈条件允许时，通过 VAAPI 在 GPU 上进行 H.264 编码（见下方说明），否则使用软件编码 |
| GIF 导出 | ✅ | ✅ | ✅ |

:::note Linux 上的 MP4 导出
实时预览和 MP4 导出背后的 GPU 合成器有三个后端：Windows 上是 Direct3D 11，macOS 上是 Metal，Linux 上是 wgpu/WGSL，三个平台的构建都包含它。在 Linux 上，如果 GPU 驱动提供 VAAPI，*并且* Vulkan 设备能以 dmabuf 形式交出帧（`VK_KHR_external_memory_fd` 和 `VK_EXT_external_memory_dma_buf`），H.264 导出会把每个合成好的帧直接交给 `h264_vaapi`，无需经过 CPU 拷贝。只要缺少其中任何一项（没有渲染节点、驱动不支持 VAAPI、Vulkan 设备不支持这些扩展），导出就会回退到软件编码器，只是耗时更长，其他一切不变。
:::

下一步：[快速上手](./quick-start.md)会带你完成第一次录制。
