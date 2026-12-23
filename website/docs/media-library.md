---
id: media-library
title: Media library & clips
sidebar_position: 5
description: "Manage sources and clips in OpenScreen: import videos, then trim, crop, and reorder clips on one timeline, and set the project output size."
keywords:
  - media library
  - video clips
  - trim video
  - crop video
  - timeline
---

# Media library & clips

Use the **Media** panel to add your recordings. Use the timeline to decide which parts to keep.

## Media mode

Import a video in **Media**. If it isn’t on the timeline yet, drag it to the clip row. Use `M` for audio and [image annotations](./editing-timeline.md#annotations) for a logo.

[Transcribing](./captions.md#transcribing)

## Clips on the timeline

The bottom row of the timeline is the clip strip. Each clip shows its own waveform.

**Reading the waveform.** When both are present, recorded or generated speech appears above the center line and system sound and added tracks below. Dots mark text waiting for a voice. Drag an inserted clip to move its text, voice and picture together.

- **Drag to reorder.** The regions on top follow their clip — a zoom you placed on a clip stays on that clip when it moves.
- **Double-click** (or the pencil on a clip) opens **Edit clip**: in/out points with a scrubbable range, and a crop rectangle with draggable handles, numeric X/Y/W/H, and ratio presets. Crop is per clip.
- **Delete clip** removes it from the timeline; the source stays in the media library.
- **Drop a video source onto the clip row** to add it at the end of the timeline, then drag it where it belongs.

Clips are always contiguous — no gaps, no overlaps. Removing or reordering one closes the ruler up behind it.

## Output size

The **Format** control in the **Composition** facet sets the shape of the frame; **Original** lists the actual shapes of the clips in your project. Every clip gets fitted into that frame, so mixing a 16:9 screen recording with a 9:16 phone capture in one timeline works — see [Export](./export.md#resolution) for what resolution comes out. **Auto** is offered only while every clip shares one shape and camera layout: it then wraps the frame around them, with the padding.

## Starting a project

**New project** asks for a name and a starting point:

- **Screen recording** — jumps straight into [Record mode](./recording.md#recording-from-the-editor-rec-mode).
- **Import media** — opens the file picker.

Keep the `.openscreen` file and all its source media together. The project saves automatically. Export a separate copy to share.

## Managing recordings

When you delete a project, you can also move its recordings to the trash. Only files recorded by OpenScreen that no other project uses are eligible. Imported videos stay in place.

**Manage recordings** in the OpenScreen menu lists every take in your recordings folder, newest first, with its size and the projects that use it. Tick the ones to remove, or use **Select unused**, then **Delete**: they go to the system Trash (**Recycle Bin** on Windows) with their cursor and camera files. If a selected take is still used by a project, the confirm names that project, since it will lose that media. If the Trash refuses, OpenScreen asks before deleting them permanently. Takes used by the project open in the editor are listed but can't be deleted.
