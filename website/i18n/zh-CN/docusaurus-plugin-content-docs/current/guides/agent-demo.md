---
id: agent-demo
title: 与智能体一起制作产品演示
sidebar_label: 用智能体制作演示
description: "在 OpenScreen 中与智能体一起编写脚本、编辑旁白、添加数字人并导出 MP4。"
---

# 与智能体一起制作产品演示

选择一项观众能跟着做的操作。首页视频演示了如何从照片中提取配色并分享。你也可以[自己录制演示](./product-demo-video.md)，然后直接开始剪辑。

## 给智能体下达任务 {#give-your-agent-a-brief}

> 请在演示工作区打开 Nuance，展示如何拖入一张照片、调整一种颜色并复制分享链接。先写一个包含三个镜头的脚本，然后录制操作步骤。加入我的声音和数字人，在我讲解每一步时放大相应的区域。进行任何付费生成前，请先告诉我会发送哪些内容，等我同意后再继续。将成片以 1080p MP4 格式保存在本机。

## 连接 OpenScreen {#connect-openscreen}

在智能体的 MCP 设置中，将可执行文件 `openscreen-mcp`（Windows 上为 `openscreen-mcp.exe`）添加为本地 stdio 服务器。把示例路径替换为项目文件夹的绝对路径。只需读取时，请省略 `--allow-edits`。

```sh
openscreen-mcp --projects-dir "/path/to/projects" --allow-edits
```

智能体需要其他工具来操作应用和录制屏幕，也可以直接导入已有录像。请在编辑器中关闭项目，并将原始文件保留在原处。

发送付费请求时，独立的 stdio 服务器会读取启动环境中的 `FAL_KEY` 或 `FAL_API_KEY`。桌面应用可以使用已保存的密钥。不要把密钥放进提示词或工具参数。重新连接后，请先创建新的检查点再编辑。

## 从录制到导出 MP4 {#from-recording-to-mp4}

1. **准备剪辑。** 请智能体用 `createProject` 创建项目，用 `createCheckpoint` 保存还原点，再用 `importRecording` 导入录像。如果录制了人声，可用 `transcribeClip` 调用已安装的 Whisper 模型在本地转写。

2. **修改文稿。** 读取 `getNarration` 的结果，将 `revision` 作为 `expectedRevision` 传给 `editNarration`。`write` 的 `overtype` 模式使用现有时长。需要定格画面时使用 `insert`。用当前项目 ID 和修订号预览开头的第一句话。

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

    移除 `preview` 即可保存。重新读取更新后的位置，再通过 `setMedia` 为该段请求语音和摄像头画面。如需保留原声，设置 `voice: false` 和 `camera: true`。

3. **选择数字人。** 固定摄像头，正对镜头录制一段视频。在本次请求的 `avatarReference.videoSamplePath` 中指定 MP4 的绝对路径。克隆声音时还可附加 WAV 文件。复现他人的肖像或声音前请征得本人同意。

4. **检查计划。** 在本地调用 `reviewNarration`。检查缺少的设置、缓存结果、`paid` 和选用的样本。向 `generateNarration` 传入相同的参考资料及最新的 `reviewId`。仅在得到明确批准后设置 `allowPaid: true`。文稿或文件变更后，请重新检查。[发送给 fal 的数据](../voice-and-avatar.md#review)。

    如果 `ready` 为 `false`，请按 `setup` 的提示操作后重新检查。使用 `avatarReference` 时，可以通过 `videoUsed` 和 `voiceSampleUsed` 查看样本是否被选用。

5. **检查成片。** 依次运行 `validateDocument` 和 `exportVideo`。注意停顿是否自然，以及每次缩放开始时的表情。只需调整摄像头画面时，可以保留原声轨。请将 `outputPath` 设为新 `.mp4` 文件的绝对路径。导出仅使用项目中已有的媒体。

:::note
使用本地 MP4（最大 128 MiB）的绝对路径。也可在 `avatarReference.voiceSamplePath` 中指定 WAV（最大 16 MiB）的绝对路径。每个文件时长为 1 至 60 秒。优先使用可用的摄像头录制画面。每段口型同步最多使用八秒参考视频，较长的句子可能出现重复动作。
:::
