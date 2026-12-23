---
id: faq
title: "OpenScreen FAQ: license, privacy and links"
sidebar_label: FAQ
description: "OpenScreen licensing, offline use, supported systems, optional services and troubleshooting."
keywords:
  - OpenScreen FAQ
  - free for commercial use
  - MIT license
  - no watermark
  - offline screen recorder
  - OpenScreen original project
---

# OpenScreen FAQ

## Is OpenScreen free for commercial use?

**Yes.** OpenScreen is released under the [MIT license](https://github.com/getopenscreen/openscreen/blob/main/LICENSE).

- You can use, copy, modify, distribute and sell it. The one condition is to keep the copyright and permission notice with copies of the software.
- The license text covers the software. It says nothing about the videos you make with it.
- There is no account, no paid tier and no premium feature.

## Does OpenScreen add a watermark?

**No.** MP4 and GIF exports carry no watermark, and there is no paid version that removes one. See [Export](./export.md) for the formats.

## Does OpenScreen work offline?

Record, edit and export locally without an account. Whisper transcribes on your computer once you download a model. Optional online services can charge for chat, translation, voice and lip-sync.

## What data leaves my computer? {#data-sharing}

Optional voice generation can send your script and, for cloning, a voice sample to fal. Lip sync sends the audio and a video excerpt. These services may cost money. When using an agent, review the requests with `reviewNarration` before approving paid generation with `generateNarration`. See the [agent demo guide](./guides/agent-demo.md).

[Voice and avatar](./voice-and-avatar.md#review) · [Privacy policy](/privacy/)

## Why is the transcript empty? {#empty-transcript}

Whisper uses the microphone track on recordings with separate audio. System audio and added music won’t produce a transcript. For an imported video, check the audio in the source file. Keep `-voice.wav` and `-system.wav` beside the video when moving a recording.

[Transcribing](./captions.md#transcribing)

## Can I check the cost before generating a voice? {#check-generation-cost}

Open **Generate…** and check which passages need a request and which can reuse local results. Check the provider’s rates before you confirm. With an agent, ask to see the result of `reviewNarration` first.

[Voice and avatar](./voice-and-avatar.md) · [Demo with an agent](./guides/agent-demo.md)

## Which systems does OpenScreen run on?

- **Windows x64** · Installer `.exe` or portable `.zip`
- **macOS on Apple silicon** · `.dmg` or application `.zip`
- **Linux x86-64** · AppImage, `.deb` or `.tar.gz`

[Installation](./installation.md) has the steps for each platform.

## Is this the original OpenScreen project?

**It is the continuation of it.**

- Siddharth Vaddem created OpenScreen and archived the [original repository](https://github.com/siddharthvaddem/openscreen).
- Development moved to [getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) with his approval, under the same name and the same MIT license.
- The archived README now points to this repository. Etienne Lescot, one of the original core contributors, maintains it.
- The archived repository receives no updates. [Picking up OpenScreen](/blog/2026/06/15/picking-up-openscreen/) explains the handover.

## Is OpenScreen related to openscreen.io or openscreen.net?

- **openscreen.io:** no. It is a different product, Open Screen, which its site presents as a screen recorder for macOS. OpenScreen is not affiliated with it.
- **openscreen.net:** it is not an official OpenScreen site.

## What are the official OpenScreen links?

| What | Link |
|---|---|
| Website | [getopenscreen.com](https://getopenscreen.com/) |
| Source code, releases and issues | [github.com/getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) |
| Discord | [getopenscreen.com/discord](https://getopenscreen.com/discord/) |
| Original project, archived and read-only | [github.com/siddharthvaddem/openscreen](https://github.com/siddharthvaddem/openscreen) |

Bug reports and feature requests go to [GitHub issues](https://github.com/getopenscreen/openscreen/issues).

## What doesn't OpenScreen do?

- **Hosted sharing.** No share links, cloud storage, team workspaces or comments. Your files stay on your disk. See [OpenScreen as a Loom alternative](/alternatives/loom/).
- **Live streaming.** See [OpenScreen vs OBS Studio](/compare/openscreen-vs-obs/).
- **Mobile.** No mobile app, and no iOS or Android capture.

## How do I get started?

1. Get the installer for your system from the [download page](/download/).
2. Follow [Installation](./installation.md) for your platform.
3. Record, trim and export a first video with the [Quick start](./quick-start.md).
