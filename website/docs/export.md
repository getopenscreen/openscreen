---
id: export
title: Export screen recordings to MP4 or GIF
sidebar_position: 9
sidebar_label: Export
description: "Export from OpenScreen to MP4 (720p, 1080p, or source resolution, H.264) or animated GIF, and how the GPU render and encode path works on each OS."
keywords:
  - export MP4
  - H.264
  - animated GIF
  - video export
  - 1080p
---

# Export screen recordings to MP4 or GIF

Click **Export** in the top bar to open the export dialog.

## Formats

- **MP4** — quality **720p**, **1080p**, or **Source**; frame rate 24 / 30 / 60 fps; codec **H.264**.
- **GIF** — frame rate 15 / 20 / 25 / 30 fps, size Small / Medium / Large / Original, and a **Loop** toggle.

## Resolution

Start with 1080p for a product demo. Check the output dimensions after cropping or changing the layout. Choose **Source** if you want to base the resolution on your clips.

## Exporting

1. Configure format and quality, then hit **Export**.
2. Pick a save location in the native file dialog.
3. The dialog reports real progress from the encoder: rendered frames out of total, plus an ETA, then a writing phase.
4. On success, **Show in folder** jumps straight to the file.

Play the exported file. Check the framing, the last subtitle and the transitions between recorded and generated speech. For a scripted export, use the [command line](./cli.md#native-cli).

## Separate subtitle files {#subtitle-files}

To let viewers switch subtitles on and off, use **Export SRT** or **Export VTT** in the caption controls. Turn off visible captions before exporting the video to avoid showing the text twice. An agent can save the same formats with `exportCaptions`.

[Captions](./captions.md#captions)

## How MP4 is rendered

OpenScreen uses native capture and renders the preview and export on the GPU. The encoder depends on your hardware and drivers.

MP4 and GIF export both work on Windows, macOS, and Linux. What differs is speed on Linux: H.264 uses the GPU only when VAAPI and the Vulkan device support it, and falls back to a software encoder otherwise. The [MP4 export on Linux](./installation.md#platform-differences) note lists what the GPU path needs.

## Exported file vs. project file

Keep the `.openscreen` file and all its source media together. The project saves automatically. Export a separate copy to share.

[Saving your work](./editing-timeline.md#saving-your-work)
