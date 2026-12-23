---
id: faq
title: "OpenScreen 常见问题：许可证、隐私和链接"
sidebar_label: 常见问题
description: "OpenScreen 许可、离线使用、支持的系统、可选服务与故障排查。"
keywords:
  - OpenScreen 常见问题
  - 免费商用
  - MIT 许可证
  - 无水印
  - 离线录屏软件
  - OpenScreen 原项目
---

# OpenScreen 常见问题

## OpenScreen 可以免费商用吗？ {#is-openscreen-free-for-commercial-use}

**可以**。OpenScreen 以 [MIT 许可证](https://github.com/getopenscreen/openscreen/blob/main/LICENSE)发布。

- 你可以使用、复制、修改、分发和出售它。唯一的条件是：在软件的副本中保留版权声明和许可声明。
- 许可证文本针对的是软件本身，并未提及你用它制作的视频。
- 没有账号，没有付费版，也没有高级功能。

## OpenScreen 会添加水印吗？ {#does-openscreen-add-a-watermark}

**不会**。导出的 MP4 和 GIF 都没有水印，也不存在去除水印的付费版本。支持的格式请参阅[导出](./export.md)。

## OpenScreen 可以离线使用吗？ {#does-openscreen-work-offline}

无需账号即可在本地录制、编辑和导出。下载模型后，Whisper 在你的电脑上转写。可选的在线聊天、翻译、语音生成和口型同步服务可能收费。

## 哪些数据会发送到外部？ {#data-sharing}

可选的语音生成功能可能会将脚本发送至 fal。克隆声音时还可能发送声音样本。口型同步会发送音频和一段视频。这些服务可能收费。使用智能体时，请先用 `reviewNarration` 查看请求，再授权通过 `generateNarration` 进行付费生成。请参阅[用智能体制作演示的指南](./guides/agent-demo.md)。

[配音和数字人](./voice-and-avatar.md#review) · [隐私政策](/privacy/)

## 为什么转写为空？ {#empty-transcript}

音轨分开时，Whisper 只转写麦克风录音。系统声音和后加的音乐不会生成文字。若导入了视频，请检查源文件中的声音。移动录像时，将 `-voice.wav` 和 `-system.wav` 与视频放在一起。

[转录](./captions.md#transcribing)

## 生成配音前怎样确认费用？ {#check-generation-cost}

打开**生成…**，查看哪些段落需要请求服务，哪些能复用本地结果。确认前先查看服务商报价。使用智能体时，先请它展示 `reviewNarration` 的结果。

[配音和数字人](./voice-and-avatar.md) · [用智能体制作演示](./guides/agent-demo.md)

## OpenScreen 支持哪些系统？ {#which-systems-does-openscreen-run-on}

- **Windows x64** · `.exe` 安装程序或 `.zip` 便携版
- **搭载 Apple 芯片的 Mac** · `.dmg` 或 `.zip` 应用包
- **Linux x86-64** · AppImage、`.deb` 或 `.tar.gz`

[安装](./installation.md)页面列出了各平台的安装步骤。

## 这是原版 OpenScreen 项目吗？ {#is-this-the-original-openscreen-project}

**这是它的延续**。

- Siddharth Vaddem 创建了 OpenScreen，并归档了[原始仓库](https://github.com/siddharthvaddem/openscreen)。
- 经他同意，开发迁移到了 [getopenscreen/openscreen](https://github.com/getopenscreen/openscreen)，沿用相同的名称和相同的 MIT 许可证。
- 已归档的 README 现在指向本仓库。本项目由原项目的核心贡献者之一 Etienne Lescot 维护。
- 已归档的仓库不再更新。交接经过见 [Picking up OpenScreen（英文）](/blog/2026/06/15/picking-up-openscreen/)。

## OpenScreen 与 openscreen.io 或 openscreen.net 有关系吗？ {#is-openscreen-related-to-openscreenio-or-openscreennet}

- **openscreen.io**：没有关系。那是另一个产品 Open Screen，其网站将它介绍为一款 macOS 录屏软件。OpenScreen 与它没有任何关联。
- **openscreen.net**：不是 OpenScreen 的官方网站。

## OpenScreen 的官方链接有哪些？ {#what-are-the-official-openscreen-links}

| 内容 | 链接 |
|---|---|
| 网站 | [getopenscreen.com](https://getopenscreen.com/) |
| 源代码、版本发布和 Issue | [github.com/getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) |
| Discord | [getopenscreen.com/discord](https://getopenscreen.com/discord/) |
| 原项目，已归档，只读 | [github.com/siddharthvaddem/openscreen](https://github.com/siddharthvaddem/openscreen) |

错误报告和功能请求请提交到 [GitHub issues](https://github.com/getopenscreen/openscreen/issues)。

## OpenScreen 不能做什么？ {#what-doesnt-openscreen-do}

- **在线托管分享**。没有分享链接、云存储、团队空间或评论功能。你的文件保留在你的磁盘上。请参阅 [OpenScreen 作为 Loom 替代方案](/alternatives/loom/)。
- **直播**。请参阅 [OpenScreen 与 OBS Studio 对比](/compare/openscreen-vs-obs/)。
- **移动端**。没有移动应用，也不能录制 iOS 或 Android。

## 如何开始使用？ {#how-do-i-get-started}

1. 从[下载页面](/download/)获取适合你系统的安装程序。
2. 按照[安装](./installation.md)中对应平台的步骤操作。
3. 跟着[快速上手](./quick-start.md)，录制、修剪并导出你的第一个视频。
