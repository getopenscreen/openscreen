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

Recording happens through the **HUD** — a draggable, always-on-top overlay pill. It ignores mouse clicks everywhere except its own controls, so it never gets in the way of the app you're recording.

## Choosing a source

The source picker button shows the currently selected screen or window (truncated) and is disabled once recording starts. Clicking it opens a separate window with two tabs:

- **Screens** — one card per display.
- **Windows** — one card per open window, with its app icon.

Pick a thumbnail and hit **Select**. On macOS 15.2 and later, the button opens Apple's system picker instead. If no source is selected when you hit record, OpenScreen opens the picker first and starts recording automatically once you choose one.

There is no region capture: you record a whole screen or a window, and crop the frame afterwards, clip by clip, in the editor.

On Linux the HUD shows no source picker, only *Your system will ask what to share*. The ScreenCast portal owns that choice: pressing record opens your desktop's sharing dialog before the countdown, and it asks again on every take.

## Audio

Three toggles live in a single control group:

- **System audio** — captures what's playing on the machine. Disabled once recording starts.
- **Microphone** — records your voice. **Device settings** (the gear) picks the input device and shows a live level meter, so you can confirm the right mic before you go live.
- **Webcam** — records you as its own track, composited later in the editor. **Device settings** picks the camera and its quality, with a preview.

System audio support depends on your OS — see [platform differences](./installation.md#platform-differences).

## Cursor mode

On Windows, macOS, and Linux, a cursor-mode toggle switches between:
- **Editable overlay** (default) — the OS cursor stays out of the pixels and its movement is recorded as data, so OpenScreen can draw a cursor you theme, resize, and animate in the editor.
- **System** — records the OS cursor as-is, unedited.

What the editable overlay captures depends on the platform:
- **Windows** — the real cursor shape and clicks.
- **macOS** — the cursor shape and clicks, which need the Accessibility permission. In this mode, pressing record without it opens the permissions window instead of starting (see [macOS installation](./installation.md#macos)).
- **Linux** — position and shape through the ScreenCast portal, plus left clicks when your user can read the mouse, through a udev rule (recommended) or the `input` group (see [Mouse clicks on Wayland](./installation.md#mouse-clicks-on-wayland)).

A Linux take that falls back to [browser capture](#native-vs-browser-capture) records the system cursor, whichever mode you picked.

## Keystroke overlay (Windows, optional)

On Windows you can show a short badge on screen for each key you press while recording. It is a **live hint for the person recording**: the badges are drawn on a capture-excluded overlay, so they stay out of the saved video on Windows 11 22H2 and later. Keys are not written to the recording or the project, so viewers cannot show them later.

The setting is **off by default** — turn it on with the *Show keystrokes* row in the editor's Record mode. Enabling it installs a low-level keyboard hook for the duration of a take, which observes every key typed while recording; leave it off when recording sensitive input such as passwords. It works in both cursor modes.

The row is only offered where content protection actually takes effect. On Windows before 11 22H2 a click-through window cannot be protected, and `OPENSCREEN_DISABLE_CONTENT_PROTECTION=1` (the [2.0.0 workaround](./faq.md#why-cant-i-click-the-recording-bar-on-windows-10)) turns protection off everywhere. In either case badges — including passwords typed during the take — would be saved into the video, so the row reads *Unavailable* and neither the overlay nor the keyboard hook starts. Remove that environment variable and use Windows 11 22H2 or later to enable the feature.

## Recording controls

- **Record / Stop** — its tooltip reads *Start recording* when idle (*Choose a screen or window to record* with no source picked), and a live `mm:ss` elapsed timer shows while recording (it turns amber if paused).
- **Pause / Resume** — available mid-recording.
- **Restart** — throws away the current take and starts fresh.
- **Cancel** — discards the current take without saving.
- **Open Studio** — switches to the editor (hidden while recording).

## Countdown

Hitting record triggers a 3‑2‑1 countdown, rendered as a full-desktop overlay, before capture actually starts.

## Other HUD controls

- **Layout toggle** — switches the HUD between horizontal and vertical, persisted across sessions.
- **Device settings** (the gear) — the selected mic and camera, without leaving the HUD.
- **Notes** — opens a small rich-text scratchpad window, handy for a script or cue sheet while you record. It's saved locally between sessions. The window stays on top on the desktop where supported. On native Wayland, Notes can go behind other windows because the standard protocol for normal windows has no keep-above request. Some desktops offer their own setting, such as KDE's Keep Above Others. On macOS, Notes does not appear over another app's full-screen Space.
- **Language** — a locale picker (15 languages) that only affects the OpenScreen UI, not your recording.
- Window controls to hide the HUD or quit the app.

## Recording from the editor (Record mode) {#recording-from-the-editor-rec-mode}

You don't have to start from the HUD. In the editor, switch the top bar to **Record** to get a full-size pre-flight page instead of a pill:

- **Source** — same screen/window picker, in a modal, or Apple's system picker on macOS 15.2 and later. On Linux this row also reads *Your system will ask what to share*, and the portal dialog does the choosing.
- **System audio**, **Microphone**, **Camera** — each an on/off row; mic and camera expand to a device list, and the camera shows a live preview so you can frame yourself before going live.
- **Editable cursor** — on means the editable overlay cursor, off means the plain system cursor.
- **Show keystrokes** (Windows only, off by default) — shows a live badge for each key during a take. See [Keystroke overlay](#keystroke-overlay-windows-optional).

**Start recording** opens the recording widget and closes the editor window; cancelling drops you back into Edit mode. This is also the starting point **New project → Screen recording** takes you to.

## Native vs. browser capture

Every platform records the screen through a native helper: ScreenCaptureKit on macOS, Windows Graphics Capture on Windows 10 build 19041 and later, and PipeWire through the ScreenCast portal on Linux. The webcam is captured natively on Windows only; macOS and Linux record it through the browser. On all three it is saved as a separate file and composited in the editor.

Browser capture replaces the native helper only on Windows builds older than 19041, or when a Windows or Linux build is missing its helper. A native helper that fails does not fall back: the recording reports the error. See the full [platform differences table](./installation.md#platform-differences).

Once you've stopped recording, head to [Editing & timeline](./editing-timeline.md) to cut it into shape — or to [Media library](./media-library.md) if you're assembling several takes.
