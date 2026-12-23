---
id: ai-editing
title: AI 剪輯
sidebar_position: 8
description: "透過 MCP 使用自己的代理程式，或將模型連接到編輯器的聊天面板。檢查修改、控管權限並核准配音和虛擬人像請求。"
keywords:
  - AI 影片剪輯
  - LLM 影片編輯器
  - 聊天剪輯
  - 自備金鑰
  - 隱私
---

# AI 剪輯

在編輯器開啟專案即可使用聊天功能。透過 MCP 交給外部代理程式編輯前，請先關閉專案。

## 使用 Claude Code、Codex 或其他 MCP 用戶端 {#using-claude-code-codex-or-another-mcp-client}

```sh
openscreen-mcp --projects-dir "/path/to/projects"
```

代理程式可透過 `listProjects` 和 `getProjectSummary` 查看已關閉的專案。編輯時用 `--allow-edits` 啟動伺服器，再用 `createCheckpoint` 建立檢查點。用 `restoreCheckpoint` 復原。

[連接 OpenScreen](./guides/agent-demo.md#connect-openscreen)

## 讓代理製作整支影片 {#letting-an-agent-make-the-whole-video}

讓代理程式撰寫腳本並用自己的工具錄製應用程式，或提供現有影片供它匯入。付費生成前，請它列出剪輯計畫並用 `reviewNarration` 核對配音和虛擬人像設定。

[用代理程式製作示範](./guides/agent-demo.md) · [配音和虛擬人像](./voice-and-avatar.md) · [CLI](./cli.md)

## 連接提供者 {#connecting-a-provider}

每個專案都有獨立的聊天記錄。在 **AI 設定**中選擇供應商和模型，視需要加入 API 金鑰。模型可能收到你的訊息和聊天工具讀取的專案資料，包括逐字稿。

聊天支援 Claude、Gemini、OpenAI 等模型。使用本機模型時，選擇自訂供應商，填入伺服器位址和模型名稱。

## 使用代理 {#using-the-agent}

> 當我按一下「分享」時放大按鈕，連結出現後恢復整個視窗。保留原音。

播放修改結果。在編輯器中按 `Ctrl+Z` 或 `⌘Z` 復原。根據滑鼠點擊記錄進行的自動縮放可在本機執行，無需連接 AI 服務。

[自訂效果](./effects.md) · [翻譯](./captions.md#translation)
