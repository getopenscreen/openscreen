---
id: export
title: 将屏幕录制导出为 MP4 或 GIF
sidebar_position: 9
sidebar_label: 导出
description: "从 OpenScreen 导出 MP4（720p、1080p 或源分辨率，H.264）或 GIF 动图，并了解各操作系统上 GPU 渲染与编码的流程。"
keywords:
  - 导出 MP4
  - H.264
  - GIF 动图
  - 视频导出
  - 1080p
---

# 将屏幕录制导出为 MP4 或 GIF

点击顶栏中的**导出**，打开导出对话框。

## 格式 {#formats}

- **MP4**：画质可选 **720p**、**1080p** 或 **Source**；帧率 24 / 30 / 60 fps；编码格式为 **H.264**。
- **GIF**：帧率 15 / 20 / 25 / 30 fps，尺寸 Small / Medium / Large / Original，以及**循环播放 GIF**开关。

## 分辨率 {#resolution}

产品演示可以先试 1080p。裁剪或更改布局后检查输出尺寸。选择**源分辨率**可根据片段确定分辨率。

## 导出步骤 {#exporting}

1. 设置好格式和画质，然后点击**导出**。
2. 在系统原生的文件对话框中选择保存位置。
3. 对话框会显示来自编码器的真实进度：已渲染帧数和总帧数，以及预计剩余时间，随后是写入阶段。
4. 导出成功后，点击**在文件夹中显示**即可直接定位到文件。

播放导出的文件，检查构图、最后一条字幕及录音与生成语音的衔接。自动导出可使用[命令行](./cli.md#native-cli)。

## 单独导出字幕文件 {#subtitle-files}

如需让观众自行开关字幕，在字幕设置中选择**导出 SRT** 或**导出 VTT**。导出视频前关闭字幕显示，以免重复。智能体也可以用 `exportCaptions` 保存这两种格式。

[字幕](./captions.md#captions)

## MP4 的渲染方式 {#how-mp4-is-rendered}

OpenScreen 使用系统原生录制功能，并在 GPU 上渲染预览和导出画面。编码器取决于硬件和驱动程序。

MP4 和 GIF 导出在 Windows、macOS 和 Linux 上均可使用。不同的是 Linux 上的速度：只有在 VAAPI 和 Vulkan 设备支持时，H.264 才会使用 GPU，否则会回退到软件编码器。[Linux 上的 MP4 导出](./installation.md#platform-differences)这条说明列出了 GPU 路径所需的条件。

## 导出文件与项目文件 {#exported-file-vs-project-file}

请将 `.openscreen` 文件与源素材一起保留。项目会自动保存。分享时另行导出视频。

[保存你的工作](./editing-timeline.md#saving-your-work)
