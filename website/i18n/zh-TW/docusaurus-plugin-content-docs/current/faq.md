---
id: faq
title: "OpenScreen 常見問題：授權、隱私與連結"
sidebar_label: 常見問題
description: "OpenScreen 授權、離線使用、支援的系統、選用服務與疑難排解。"
keywords:
  - OpenScreen 常見問題
  - 商業用途 免費
  - MIT 授權
  - 無浮水印
  - 離線螢幕錄影
  - OpenScreen 原始專案
---

# OpenScreen 常見問題

## OpenScreen 可以免費用於商業用途嗎？ {#is-openscreen-free-for-commercial-use}

**可以。** OpenScreen 以 [MIT 授權](https://github.com/getopenscreen/openscreen/blob/main/LICENSE)釋出。

- 你可以使用、複製、修改、散布與販售它。唯一的條件是在軟體的副本中保留著作權聲明與許可聲明。
- 授權條款涵蓋的是軟體本身，並未提及你用它製作的影片。
- 沒有帳號，沒有付費方案，也沒有進階功能。

## OpenScreen 會加上浮水印嗎？ {#does-openscreen-add-a-watermark}

**不會。** MP4 與 GIF 匯出都沒有浮水印，也沒有需要付費才能移除浮水印的版本。格式說明請見[匯出](./export.md)。

## OpenScreen 可以離線使用嗎？ {#does-openscreen-work-offline}

不必註冊帳號就能在本機錄製、剪輯和匯出。下載模型後，Whisper 會在你的電腦上轉錄。選用的線上聊天、翻譯、語音生成和對嘴服務可能收費。

## 哪些資料會送到外部？ {#data-sharing}

選用語音生成功能可能會將腳本傳送至 fal。複製聲音時也可能傳送聲音樣本。嘴型同步會傳送音訊和一段影片。這些服務可能會收費。使用代理程式時，請先用 `reviewNarration` 檢查請求，再授權透過 `generateNarration` 進行付費生成。請參閱[用代理程式製作示範的指南](./guides/agent-demo.md)。

[配音和虛擬人像](./voice-and-avatar.md#review) · [隱私權政策](/privacy/)

## 為什麼逐字稿是空的？ {#empty-transcript}

音軌分開時，Whisper 只轉錄麥克風錄音。系統音效和後加的音樂不會生成文字。若匯入了影片，請檢查原始檔案中的聲音。移動錄影時，請將 `-voice.wav` 和 `-system.wav` 與影片放在一起。

[轉錄](./captions.md#transcribing)

## 生成配音前如何確認費用？ {#check-generation-cost}

開啟**生成…**，查看哪些段落需要提出請求，哪些能重用本機結果。確認前先查看供應商的費率。使用代理程式時，先請它顯示 `reviewNarration` 的結果。

[配音和虛擬人像](./voice-and-avatar.md) · [用代理程式製作示範](./guides/agent-demo.md)

## OpenScreen 可以在哪些系統上執行？ {#which-systems-does-openscreen-run-on}

- **Windows x64** · `.exe` 安裝程式或 `.zip` 免安裝版
- **搭載 Apple 晶片的 Mac** · `.dmg` 或 `.zip` 應用程式封裝檔
- **Linux x86-64** · AppImage、`.deb` 或 `.tar.gz`

各平台的安裝步驟請見[安裝](./installation.md)。

## 這是原始的 OpenScreen 專案嗎？ {#is-this-the-original-openscreen-project}

**這是它的延續。**

- Siddharth Vaddem 建立了 OpenScreen，並封存了[原始儲存庫](https://github.com/siddharthvaddem/openscreen)。
- 在他的同意下，開發工作移到了 [getopenscreen/openscreen](https://github.com/getopenscreen/openscreen)，沿用相同的名稱與相同的 MIT 授權。
- 已封存的 README 現在指向本儲存庫。本專案由原專案的核心貢獻者之一 Etienne Lescot 維護。
- 已封存的儲存庫不會再有任何更新。交接經過請見 [Picking up OpenScreen（英文部落格文章）](/blog/2026/06/15/picking-up-openscreen/)。

## OpenScreen 和 openscreen.io 或 openscreen.net 有關嗎？ {#is-openscreen-related-to-openscreenio-or-openscreennet}

- **openscreen.io：** 沒有關係。那是另一個產品 Open Screen，其網站將它介紹為 macOS 的螢幕錄影軟體。OpenScreen 與它沒有任何關聯。
- **openscreen.net：** 不是 OpenScreen 的官方網站。

## OpenScreen 的官方連結有哪些？ {#what-are-the-official-openscreen-links}

| 項目 | 連結 |
|---|---|
| 網站 | [getopenscreen.com](https://getopenscreen.com/) |
| 原始碼、版本與問題回報 | [github.com/getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) |
| Discord | [getopenscreen.com/discord](https://getopenscreen.com/discord/) |
| 原始專案（已封存，唯讀） | [github.com/siddharthvaddem/openscreen](https://github.com/siddharthvaddem/openscreen) |

錯誤回報與功能請求請提交到 [GitHub issues](https://github.com/getopenscreen/openscreen/issues)。

## OpenScreen 不做哪些事？ {#what-doesnt-openscreen-do}

- **託管分享。** 沒有分享連結、雲端儲存、團隊工作區或留言功能。你的檔案會留在你的磁碟上。請參閱[以 OpenScreen 替代 Loom](/alternatives/loom/)。
- **直播。** 請參閱 [OpenScreen 與 OBS Studio 比較](/compare/openscreen-vs-obs/)。
- **行動裝置。** 沒有行動應用程式，也不支援 iOS 或 Android 擷取。

## 如何開始使用？ {#how-do-i-get-started}

1. 從[下載頁面](/download/)取得適用於你系統的安裝程式。
2. 依照[安裝](./installation.md)中對應平台的步驟安裝。
3. 依照[快速入門](./quick-start.md)錄製、修剪並匯出第一支影片。
