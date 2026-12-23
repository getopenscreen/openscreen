---
id: recording
title: Screen recording
sidebar_position: 4
sidebar_label: Recording
description: "Record a window or a whole screen with OpenScreen's HUD: system audio, microphone, webcam, cursor modes, countdown, and native capture on each platform."
keywords:
  - record screen
  - window capture
  - system audio recording
  - webcam recording
  - ScreenCaptureKit
  - Windows Graphics Capture
  - PipeWire
---

# Screen recording

Choose a window or screen. Turn on the microphone for your commentary and system audio if you want viewers to hear the app. A webcam is optional. Record a short take, stop and play it back in the editor.

## Choosing a source

Choose the window for a single app or a display if you’ll switch between apps. On macOS, use the system picker when it appears. On Wayland, press Record and choose what to share in the desktop dialog.

There is no region capture: you record a whole screen or a window, and crop the frame afterwards, clip by clip, in the editor.

## Audio

- **System audio** — captures what's playing on the machine. Disabled once recording starts.
- **Microphone** — records your voice. **Device settings** (the gear) picks the input device and shows a live level meter, so you can confirm the right mic before you go live.
- **Webcam** — records you as its own track, composited later in the editor. **Device settings** picks the camera and its quality, with a preview.

System audio support depends on your OS — see [platform differences](./installation.md#platform-differences).

Whisper uses the microphone track on recordings with separate audio. System audio and added music won’t produce a transcript. For an imported video, check the audio in the source file. Keep `-voice.wav` and `-system.wav` beside the video when moving a recording.

[Captions & transcript](./captions.md) · [Voice and avatar](./voice-and-avatar.md)

## Cursor mode

On Windows, macOS, and Linux, a cursor-mode toggle switches between:
- **Editable overlay** (default) — the OS cursor stays out of the pixels and its movement is recorded as data, so OpenScreen can draw a cursor you theme, resize, and animate in the editor.
- **System** — records the OS cursor as-is, unedited.

What the editable overlay captures depends on the platform:
- **Windows** — the real cursor shape and clicks.
- **macOS** — the cursor shape and clicks, which need the Accessibility permission. In this mode, pressing record without it opens the permissions window instead of starting (see [macOS installation](./installation.md#macos)).
- **Linux** — position and shape through the ScreenCast portal, plus left clicks when your user can read the mouse, through a udev rule (recommended) or the `input` group (see [Mouse clicks on Wayland](./installation.md#mouse-clicks-on-wayland)).

## Recording controls

- **Record / Stop** — its tooltip reads *Start recording* when idle (*Choose a screen or window to record* with no source picked), and a live `mm:ss` elapsed timer shows while recording (it turns amber if paused).
- **Pause / Resume** — available mid-recording.
- **Restart** — throws away the current take and starts fresh.
- **Cancel** — discards the current take without saving.
- **Open Studio** — switches to the editor (hidden while recording).

## Countdown

Press **Record**. If the three-second countdown is on, wait for the timer before you speak.

Enable auto-zoom on clicks before recording. If a click is missing, press `Z` at the right moment and position the focus point yourself.

## Other HUD controls

- **Device settings** (the gear) — the selected mic and camera, without leaving the HUD.
- **Notes** — opens a small rich-text scratchpad window, handy for a script or cue sheet while you record. It's saved locally between sessions. The window stays on top on the desktop where supported. On native Wayland, Notes can go behind other windows because the standard protocol for normal windows has no keep-above request. Some desktops offer their own setting, such as KDE's Keep Above Others. On macOS, Notes does not appear over another app's full-screen Space.
- Window controls to hide the HUD or quit the app.

## Recording from the editor (Record mode) {#recording-from-the-editor-rec-mode}

You don't have to start from the HUD. In the editor, switch the top bar to **Record** to get a full-size pre-flight page instead of a pill:

- **System audio**, **Microphone**, **Camera** — each an on/off row; mic and camera expand to a device list, and the camera shows a live preview so you can frame yourself before going live.
- **Editable cursor** — on means the editable overlay cursor, off means the plain system cursor.

Check a short take before recording the whole demo. Listen for your voice, check the webcam framing and make sure no private notifications or notes appear.

Once you've stopped recording, head to [Editing & timeline](./editing-timeline.md) to cut it into shape — or to [Media library](./media-library.md) if you're assembling several takes.
