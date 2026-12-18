# OpenScreen 3 RC 1 for Windows x64

Try editing a screen recording from its transcript. Click a word to move the playhead, then edit a sentence and watch the timeline change across clips.

**This is an experimental, unsigned Windows build.** Keep [stable OpenScreen](https://github.com/getopenscreen/openscreen/releases/latest) installed for everyday work. Back up your projects and media first. The preview can see existing recordings and settings, and projects saved here may not reopen in older versions.

## Getting started

1. Download `OpenScreen-3-Windows-x64.zip` and its `.sha256` file from the same GitHub pre-release. In PowerShell, compare the result of `Get-FileHash .\OpenScreen-3-Windows-x64.zip -Algorithm SHA256` with the first value in the checksum file. Stop if they differ.
2. Choose **Extract All** into a new folder. Keep the DLLs and subfolders together. Open `openscreen-win.exe` to bring up the recording bar. Windows may show an unknown-publisher warning.
3. Record a short demo with a microphone or open a **copy** of a project. In the editor, choose **Transcript** and **Transcribe with local Whisper**. The first transcription downloads the required models. Speech recognition then runs on your PC.

Target a Windows 11 x64 PC with Direct3D 11 and Media Foundation. For this Whisper build, use an AVX2-capable processor and a current graphics driver that provides the Vulkan loader.

## Try a correction

- Select a phrase. **Backspace** erases the voice and keeps the picture. **Ctrl + Backspace** cuts both audio and video.
- Type or choose **Mic** to record a replacement. **Insert** adds time on a frozen frame. **Overtype** keeps the video length. Listen to the take before keeping the voice and text or just the text.
- Check the captions, play through the edit and export a short clip.

You can complete that exercise without an API key. **Generate media** is optional. Confirming a voice or camera lip-sync job sends the relevant text, audio or video to fal.ai using your API key and can incur charges. Use only material you have permission to share.

## Headless editing

The archive includes `openscreen-cli.exe` and `openscreen-mcp.exe`. Use `--help` for project folder options. Give your client a disposable project folder and enable edits explicitly when needed. Inspect the narration plan before approving any paid work.

## Feedback

[Report an issue](https://github.com/getopenscreen/openscreen/issues/new) with the preview version, Windows version, GPU, steps and expected result. A short example using disposable media helps. Leave out personal recordings, credentials and private paths.

OpenScreen uses FFmpeg under LGPL v3 or later. [FFmpeg source](https://github.com/FFmpeg/FFmpeg/archive/9b6c8969e05b4f0b29f0f85cd501be6b3e582e6b.tar.gz) and [build scripts](https://github.com/FFmpeg-Builds/FFmpeg-Builds/archive/a99e8230eae00d1cee38f23076a7a1f55cd984e2.tar.gz) are available separately. See `THIRD-PARTY-NOTICES.md` and `THIRD-PARTY-LICENSES.txt` inside the ZIP.
