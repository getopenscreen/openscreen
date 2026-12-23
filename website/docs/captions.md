---
id: captions
title: Captions & transcript
sidebar_position: 7
description: "Transcribe locally with Whisper, correct subtitles, cut video or insert a line of narration in OpenScreen."
keywords:
  - automatic captions
  - subtitles
  - Whisper transcription
  - offline transcription
  - caption translation
  - transcript editing
---

import DemoLoop from "@site/src/components/DemoLoop";

# Captions & transcript

Open **Transcript** with the clip on the timeline. If the text is missing, start transcription and let Whisper download a model if prompted. Once the model is installed, you can transcribe offline.

## Transcribing

Whisper uses the microphone track on recordings with separate audio. System audio and added music won’t produce a transcript. For an imported video, check the audio in the source file. Keep `-voice.wav` and `-system.wav` beside the video when moving a recording.

## Transcript editing

Open **Transcript** with clips on the timeline. You can edit all clips as one text on Windows, macOS and Linux. Click a word to find the frame.

- **Correct a subtitle.** Replace the misspelled word. On a recorded clip, typing or pressing `Backspace` changes the script and leaves the take in place. To change what viewers hear, [review voice generation](./voice-and-avatar.md).
- **Remove a sentence from the video.** Select it and choose **Cut video**. Playback skips the struck-through passage. Use the cut's restore control to bring it back.
- **Add a line without overwriting the next one.** Right-click where the line belongs, choose **Insert clip** and type. The frame holds while the new line plays. The following clips move to make room.

To undo a single edit, press `Ctrl+Z` or `⌘Z`. **Restore originals…** resets transcript edits, cuts, insertions and generated takes together, even after reopening the project. Read the confirmation before proceeding.

<DemoLoop name="edit-by-transcript" />

## Captions

Captions are a **live view of the transcript**, not generated text you then maintain. Change the transcript, change the caption settings, or move clips on the timeline, and the cues follow on the next frame — there's no regeneration step and no stale copy to reconcile.

In the **Transcript** facet of the inspector, click **Captions**:

| Section | Controls |
|---|---|
| **Show captions** | Master on/off for both preview and export. |
| **Language** | *Original (transcript)*, or any translation layer you've generated. |
| **Text** | Font, size, bold, text color. |
| **Background** | **None**, **Dark**, or **Light** plate behind the text, and its opacity. |

### Translation

Choose the target language and select **Translate**. OpenScreen sends the text to your configured [AI provider](./ai-editing.md). Select the original language to return to the transcript.

## Separate subtitle files {#subtitle-files}

To let viewers switch subtitles on and off, use **Export SRT** or **Export VTT** in the caption controls. Turn off visible captions before exporting the video to avoid showing the text twice. An agent can save the same formats with `exportCaptions`.

[Voice and avatar](./voice-and-avatar.md) · [Export](./export.md)
