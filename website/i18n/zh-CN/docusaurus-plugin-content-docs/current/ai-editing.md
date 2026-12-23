---
id: ai-editing
title: AI 编辑
sidebar_position: 8
description: "通过 MCP 使用自己的智能体，或将模型接入编辑器聊天面板。检查修改、控制权限并批准配音和数字人请求。"
keywords:
  - AI 视频剪辑
  - LLM 视频编辑
  - 聊天编辑
  - 自带密钥
  - 隐私
---

# AI 编辑

在编辑器中打开项目即可使用聊天功能。通过 MCP 交给外部智能体编辑前，请先关闭该项目。

## 使用 Claude Code、Codex 或其他 MCP 客户端 {#using-claude-code-codex-or-another-mcp-client}

```sh
openscreen-mcp --projects-dir "/path/to/projects"
```

智能体可通过 `listProjects` 和 `getProjectSummary` 查看已关闭的项目。编辑时用 `--allow-edits` 启动服务器，再用 `createCheckpoint` 创建检查点。用 `restoreCheckpoint` 恢复。

[连接 OpenScreen](./guides/agent-demo.md#connect-openscreen)

## 让 AI 代理制作整段视频 {#letting-an-agent-make-the-whole-video}

让智能体撰写脚本并用自己的工具录制应用，或提供已有视频供其导入。付费生成前，请它展示剪辑方案并使用 `reviewNarration` 核对配音和数字人设置。

[用智能体制作演示](./guides/agent-demo.md) · [配音和数字人](./voice-and-avatar.md) · [CLI](./cli.md)

## 连接提供方 {#connecting-a-provider}

每个项目都有独立的聊天记录。在 **AI 设置**中选择服务商和模型，按需添加 API 密钥。模型可能收到你的消息和聊天工具读取的项目数据，包括转写文本。

聊天支持 Claude、Gemini、OpenAI 等模型。使用本地模型时，选择自定义服务商，填写服务器地址和模型名称。

## 使用 AI 代理 {#using-the-agent}

> 当我点击“分享”时放大按钮，链接出现后恢复整个窗口。保留原声。

回放修改结果。在编辑器中按 `Ctrl+Z` 或 `⌘Z` 撤销。基于录制点击的自动缩放可在本地运行，无需连接 AI 服务商。

[自定义效果](./effects.md) · [翻译](./captions.md#translation)
