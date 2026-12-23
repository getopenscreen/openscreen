---
id: export
title: 將螢幕錄影匯出為 MP4 或 GIF
sidebar_position: 9
sidebar_label: 匯出
description: "從 OpenScreen 匯出 MP4（720p、1080p 或原始解析度，H.264）或 GIF 動畫，並說明各作業系統上 GPU 算繪與編碼的處理流程。"
keywords:
  - 匯出 MP4
  - H.264
  - GIF 動畫
  - 影片匯出
  - 1080p
---

# 將螢幕錄影匯出為 MP4 或 GIF

點擊頂端列的**匯出**，即可開啟匯出對話框。

## 格式 {#formats}

- **MP4**：畫質可選 **720p**、**1080p** 或 **Source**；影格率 24 / 30 / 60 fps；編碼格式為 **H.264**。
- **GIF**：影格率 15 / 20 / 25 / 30 fps，大小 Small / Medium / Large / Original，以及**循環**開關。

## 解析度 {#resolution}

產品示範可以先試 1080p。裁切或更改版面後檢查輸出尺寸。選擇**來源**可根據片段決定解析度。

## 匯出步驟 {#exporting}

1. 設定格式與畫質，然後按下**匯出**。
2. 在系統原生的檔案對話框中選擇儲存位置。
3. 對話框會顯示來自編碼器的實際進度：已算繪的影格數與總影格數，以及預估剩餘時間，接著是寫入階段。
4. 成功後，**在資料夾中顯示**會直接帶你找到檔案。

播放匯出的檔案，檢查構圖、最後一條字幕及錄音與生成語音的銜接。自動匯出可使用[命令列](./cli.md#native-cli)。

## 另外匯出字幕檔 {#subtitle-files}

若想讓觀眾自行開關字幕，在字幕設定中選擇**匯出 SRT** 或**匯出 VTT**。匯出影片前關閉字幕顯示，以免重複。代理程式也可以用 `exportCaptions` 儲存這兩種格式。

[字幕](./captions.md#captions)

## MP4 的算繪方式 {#how-mp4-is-rendered}

OpenScreen 使用系統原生擷取功能，以 GPU 算繪預覽和匯出畫面。編碼器取決於硬體和驅動程式。

MP4 與 GIF 匯出在 Windows、macOS 與 Linux 上都能使用。不同之處在於 Linux 上的速度：H.264 只有在 VAAPI 與 Vulkan 裝置都支援時才會使用 GPU，否則會退回軟體編碼器。GPU 路徑的需求列在 [Linux 上的 MP4 匯出](./installation.md#platform-differences)說明中。

## 匯出檔與專案檔 {#exported-file-vs-project-file}

請將 `.openscreen` 檔案和原始素材一起保留。專案會自動儲存。分享時另外匯出影片。

[儲存作品](./editing-timeline.md#saving-your-work)
