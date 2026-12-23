---
id: editing-timeline
title: Editing & timeline
sidebar_position: 6
description: "Arrange clips, read the audio waveform and adjust zooms, cuts, camera layouts, speed and annotations in the OpenScreen editor."
keywords:
  - video timeline editor
  - zoom regions
  - speed ramping
  - annotations
  - cursor smoothing
  - multi-track editing
---

# Editing & timeline

The editor has three modes, switched from the segmented control in the top bar:

| Mode | What it's for |
|---|---|
| **Media** | Your project's clips: import, search, inspect transcripts, drag onto the timeline. See [Media library](./media-library.md). |
| **Edit** | The preview, the floating inspector, and the full timeline. This is where the project is actually edited. |
| **Record** | Pre-flight config for a new recording — mic, camera, system audio, cursor. See [Recording](./recording.md#recording-from-the-editor-rec-mode). |

Everything below describes **Edit** mode: a resizable preview on top, a timeline underneath. Drag the handle between them to rebalance the split.

Open [Transcript](./captions.md#transcript-editing) to correct a name, cut a sentence or give a new line its own still frame.

![OpenScreen on Windows with the background picker next to the preview and the zoom and camera tracks below](/img/guides/studio-en.webp)

## Floating inspector

| Facet | What it controls |
|---|---|
| **Composition** | Use a wide frame for a website and a vertical frame for a mobile feed. Try a still background so the viewer can follow the cursor. |
| **Camera layout** | Check that the selected clip has a camera track or [add an avatar](./voice-and-avatar.md) before choosing a camera layout. |
| **Audio** | The output level, applied the same way in the preview and the export. |
| **Cursor** | Only meaningful for recordings made in the editable cursor mode, on Windows, macOS, or Linux. Show/hide and auto-hide, the cursor style with its **3D cursor** switch, the cursor types (each type the video shows, drawn as recorded or as the arrow), sliders for size (up to eight times the system cursor), smoothing, and motion blur, click bounce (None, Light, Strong), and **Click impact**, which pushes the screen back on each click under every camera. |
| **Transcript** | The aggregated transcript across every clip, editable — see [Transcript editing](./captions.md#transcript-editing). Its **Captions** button turns captions on, styles them, and translates them — see [Captions & transcript](./captions.md#captions). |

Selecting a region on the timeline (a zoom, trim, annotation, speed, or Full Camera block) replaces the facet body with an inspector for that region, described below alongside each region type.

## Timeline toolbar

- **Auto-enhance** (wand icon) — a menu with two one-shot passes:
  - **Automatic zooms** — reads the recorded clicks and zooms in on them. No network, no model. [Auto zoom](/features/auto-zoom/) explains how the zooms are placed.
  - **Smart cuts** (marked *With AI*) — hands the job to the AI agent instead, which needs a [connected provider](./ai-editing.md).
- **Speed** (`S`) — adds a speed-change region at the playhead.
- **Annotation** (`A`) — adds an annotation at the playhead.
- Place the playhead at the start of the pause, press `T` and drag the edges of the trim to cover it. Replay the cut.
- **Add zoom** (`Z`) — drops an animated zoom region at the playhead.
- **Auto focus** (crosshair) — toggle; when on, every zoom region follows the cursor and the per-zoom focus control locks.
- **Change the layout** (`C`)

Drag a region's edges to resize, or drag the block to move it. Regions snap to the playhead, other region edges, and the timeline's start/end. `Ctrl/Cmd + C` / `Ctrl/Cmd + V` copies a selected region's attributes onto another region of the same kind.

**Reading the waveform.** When both are present, recorded or generated speech appears above the center line and system sound and added tracks below. Dots mark text waiting for a voice. Drag an inserted clip to move its text, voice and picture together.

### Zoom regions

Click a zoom block to open its inspector:
- **Zoom level** — four presets (1.5× / 1.8× / 2.2× / 3.5×) and a field for any level from 1× to 5×.
- **3D camera** — Off, Screen turned left, Screen turned right, or 3D Orbit (a camera that moves with the zoom and follows its focus mode).
- **Focus mode** — Manual (drag the focus marker in the preview) or Auto (follows the recorded cursor). Locked to Auto when the toolbar's Auto-focus toggle is on.
- **Reset focus point** — in manual mode, puts the focus back in the center.

Zoom regions placed by **Auto-enhance → Automatic zooms** open the same inspector. How that pass works, and how it compares with other recorders' automatic zooms, is on [Auto zoom](/features/auto-zoom/).

### Trim regions

Place the playhead at the start of the pause, press `T` and drag the edges of the trim to cover it. Replay the cut.

[Transcript editing](./captions.md#transcript-editing)

### Speed regions

Select a speed region and adjust the playback rate. Try 2× for a long wait and 0.5× for a quick gesture. Check the transition at both ends.

### Change the layout {#layout-regions}

Press `C` at the playhead and choose a layout for the passage. Show the screen and camera side by side, place the presenter over the recording or switch to just the camera or screen. Drag the edges to adjust the duration.

Check that the selected clip has a camera track or [add an avatar](./voice-and-avatar.md) before choosing a camera layout.

### Effect regions

Select the effect on the timeline. Move the block to change when it starts or drag its edges to adjust the duration.

[Custom effects](./effects.md)

### Annotations

Four types, picked from the **Type** row in the inspector. Switching type keeps the region's span and its place in the picture.

Text, images and arrows sit on the frame: drag them anywhere, over the padding too. Padding and the recording's size never move them, and a format change keeps their shape. A blur stays on the recording, over what it hides.

- **Text** — content, size (24, 32, 48 or 72, or any size typed next to them), background (None / Dark / Light), text color, and an appearance animation (None / Fade / Rise / Pop / Slide Left / Typewriter / Pulse). The selection box is the text itself: drag a corner to resize it.
- **Image** — upload a JPG, PNG, GIF, or WebP.
- **Arrow** — eight directions, stroke width (1–20), and color.
- **Blur** — a privacy mask. Smooth or Mosaic, rectangle or oval. Drag and resize it over the recording like any other annotation.

## Cursor styling

If your recording has editable cursor data (native capture in the editable cursor mode, on Windows, macOS, or Linux; [Cursor mode](./recording.md#cursor-mode) lists what each platform records), the Cursor facet lets you tune its style, size, smoothing, motion blur, click bounce, and click impact independently of the raw capture — the underlying cursor path is smoothed deterministically, so what you see in preview matches the final export.

## Keyboard shortcuts

**Keyboard Shortcuts**, in the OpenScreen menu (the logo at the top left), opens the shortcuts dialog, where the configurable ones can be rebound.

| Action | Default |
|---|---|
| Add Zoom | `Z` |
| Add Trim | `T` |
| Add Speed | `S` |
| Add Annotation | `A` |
| Change the layout | `C` |
| Add Audio | `M` |
| Transcript editing | `V` |
| Duplicate selection | `Ctrl/Cmd + D` |
| Play / Pause | `Space` |
| Undo | `Ctrl/Cmd + Z` |
| Redo | `Ctrl/Cmd + Shift + Z` (or `+ Y`) |
| Delete Selected (alt) | `Del` / `⌫` |
| Frame back / forward | `←` / `→` |

## Saving your work

Keep the `.openscreen` file and all its source media together. The project saves automatically. Export a separate copy to share.

Keep a copy of the project and source files before a major edit.

When you're ready, head to [Export](./export.md).
