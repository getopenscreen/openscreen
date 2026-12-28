---
id: agent-demo
title: 與 AI 代理程式一起製作產品示範
sidebar_label: 用代理程式製作示範
description: "在 OpenScreen 中與 AI 代理程式一起撰寫腳本、編輯旁白、加入虛擬人像並匯出 MP4。"
---

import DemoPrompt from "@site/src/components/DemoPrompt";

# 與 AI 代理程式一起製作產品示範

選一項觀眾能跟著做的操作。首頁影片示範如何從相片擷取配色並分享。你也可以[自行錄製示範](./product-demo-video.md)，直接進入剪輯階段。

將提示詞貼到開發應用程式時使用的對話中。代理程式必須能在本機執行指令並操作應用程式。經你同意後，它可以安裝 OpenScreen、錄製一個視窗，並將 MP4 儲存在本機。

<DemoPrompt source="guide" />

## 交代示範內容 {#give-your-agent-a-brief}

> 請在示範工作區開啟 Nuance，示範如何拖入一張相片、調整其中一種顏色，再複製分享連結。先寫一份包含三個鏡頭的腳本，然後錄下操作步驟。加入我的聲音和虛擬人像，並在我解說每一步時放大對應區域。進行任何付費生成前，請先讓我確認要傳送的內容，等我同意後再繼續。將成品以 1080p MP4 格式儲存在本機。

## 連接 OpenScreen {#connect-openscreen}

如需手動連線，請開啟 OpenScreen，將隨附的 `openscreen-mcp` 新增為本機 stdio 伺服器。必要時請指定完整路徑（Windows 為 `openscreen-mcp.exe`）。只授予可信任的代理程式寫入權限。

```sh
openscreen-mcp --allow-edits
```

代理程式操作應用程式，OpenScreen 錄製視窗。先用 `listSources` 指定唯一的視窗，再呼叫 `startRecording`。除非明確要求，否則請關閉攝影機、麥克風和系統音訊。

傳送付費要求時，獨立的 stdio 伺服器會讀取啟動環境中的 `FAL_KEY` 或 `FAL_API_KEY`。桌面應用程式可以使用已儲存的金鑰。請勿把金鑰放入提示詞或工具引數。重新連線後，請先建立新的檢查點再編輯。

## 從錄製到匯出 MP4 {#from-recording-to-mp4}

1. **準備剪輯。** 使用 `stopRecording` 傳回的 `projectId`。如果已有錄影，請將絕對路徑當成 `videoPath` 傳給 `createProject`。編輯前用 `createCheckpoint` 建立檢查點。`transcribeClip` 使用本機 Whisper 模型轉錄語音。

2. **修改講稿。** 讀取 `getNarration` 的結果，將 `revision` 當作 `expectedRevision` 傳給 `editNarration`。`write` 的 `overtype` 模式使用現有時長。若要定格畫面，請使用 `insert`。用目前的專案 ID 和修訂版本預覽開頭的第一句話。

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

    移除 `preview` 即可儲存。重新讀取更新後的位置，再透過 `setMedia` 要求該段的語音和攝影機畫面。若要保留原音，請設定 `voice: false` 和 `camera: true`。

3. **選擇虛擬人像。** 固定攝影機，正對鏡頭錄一段影片。在這次請求的 `avatarReference.videoSamplePath` 指定 MP4 的絕對路徑。複製聲音時也可附上 WAV 檔。重現他人的肖像或聲音前，請先取得本人同意。

4. **檢查計畫。** 在本機呼叫 `reviewNarration`。檢查缺少的設定、快取結果、`paid` 和選用的樣本。將相同的參考資料及最新的 `reviewId` 傳給 `generateNarration`。只有在取得明確同意後才可設定 `allowPaid: true`。講稿或檔案變更後，請重新檢查。[傳給 fal 的資料](../voice-and-avatar.md#review)。

    若 `ready` 為 `false`，請按照 `setup` 的提示操作後重新檢查。使用 `avatarReference` 時，可以透過 `videoUsed` 和 `voiceSampleUsed` 確認樣本是否獲選。

5. **檢查成品。** 依序執行 `validateDocument` 和 `exportVideo`。留意停頓是否自然，以及每次縮放開始時的表情。若只需調整攝影機畫面，可以保留原本的音軌。請將 `outputPath` 設為新 `.mp4` 檔案的絕對路徑。匯出僅使用專案中已有的媒體。

:::note
使用本機 MP4（上限 128 MiB）的絕對路徑。也可以在 `avatarReference.voiceSamplePath` 指定 WAV（上限 16 MiB）的絕對路徑。每個檔案長度為 1 至 60 秒。可用的攝影機錄影優先。每段嘴型同步最多使用八秒參考影片，句子較長時動作可能重複。
:::
