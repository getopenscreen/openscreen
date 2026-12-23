---
id: product-demo-video
title: How to make a product demo video
sidebar_label: Product demo video
description: "Record a product demo, guide the viewer with zooms and layout changes, edit the narration, add captions and export the video."
keywords:
  - product demo video
  - how to record a software demo
  - demo video with zoom and captions
  - screen recording tutorial
  - teleprompter
---

# How to make a product demo video

This walkthrough uses a photo app. Show how to import a photo, choose a color and share the palette. You can apply the same three steps to your own product.

[Demo with an agent](../guides/agent-demo.md)

## Before you start

- Install OpenScreen from the [download page](/download/). [Installation](../installation.md) covers each platform.
- Decide where the video will be watched. That decides the shape: 16:9 for a website or docs page, 9:16 for a vertical feed, 1:1 for a square slot.
- Prepare the product: a demo account, sample data, notifications off.

## 1. Write the script in the Notes window

Open **Notes** on the recording bar. Write one action per line. Leave time after each click for the viewer to see what changed.

## 2. Record the screen or a window

Choose the window for a single app or a display if you’ll switch between apps. On macOS, use the system picker when it appears. On Wayland, press Record and choose what to share in the desktop dialog.

Turn on the microphone and check its level meter. Turn on system audio if the product makes sound, and the webcam if you want to appear on screen.

To avoid zooming too soon, leave the first 2.5 seconds of the take for the opening view. Pause after clicking so the viewer can see the result.

Press **Record**. If the three-second countdown is on, wait for the timer before you speak.

Check a short take before recording the whole demo. Listen for your voice, check the webcam framing and make sure no private notifications or notes appear.

[Recording](../recording.md)

## 3. Choose the webcam layout and background

Check that the selected clip has a camera track or [add an avatar](../voice-and-avatar.md) before choosing a camera layout.

Press `C` at the playhead and choose a layout for the passage. Show the screen and camera side by side, place the presenter over the recording or switch to just the camera or screen. Drag the edges to adjust the duration.

Use a wide frame for a website and a vertical frame for a mobile feed. Try a still background so the viewer can follow the cursor.

## 4. Add automatic zooms

Enable auto-zoom on clicks before recording. If a click is missing, press `Z` at the right moment and position the focus point yourself.

Then review them. Click a zoom to set its level (a preset from 1.5× to 3.5×, or any level up to 5× typed in), its focus mode (Auto follows the cursor, Manual holds a fixed point) and an optional 3D camera. Press `Z` to add a zoom by hand, and `Ctrl/Cmd+D` to delete one you do not want.

## 5. Cut from the transcript and speed up dead time

Open **Transcript** with the clip on the timeline. If the text is missing, start transcription and let Whisper download a model if prompted. Once the model is installed, you can transcribe offline.

- **Correct a subtitle.** Replace the misspelled word. On a recorded clip, typing or pressing `Backspace` changes the script and leaves the take in place. To change what viewers hear, [review voice generation](../voice-and-avatar.md).
- **Remove a sentence from the video.** Select it and choose **Cut video**. Playback skips the struck-through passage. Use the cut's restore control to bring it back.
- **Add a line without overwriting the next one.** Right-click where the line belongs, choose **Insert clip** and type. The frame holds while the new line plays. The following clips move to make room.

[Transcript editing](../captions.md#transcript-editing)

Select a speed region and adjust the playback rate. Try 2× for a long wait and 0.5× for a quick gesture. Check the transition at both ends.

**Join several takes.** Switch to **Media**, use **Import media** if a take is not listed yet, then drag its card onto the clip row: it lands at the end of the timeline, and you drag it into place. See [Media library](../media-library.md).

## 6. Blur private data, annotate, add sound

Press `A` to add an annotation, then pick its **Type**:

- **Blur**: Smooth or Mosaic, rectangle or oval. Place it over emails, API keys or customer names, stretch its region over every frame that shows them, then scrub through to check.
- **Text**: with an optional animation (Fade, Rise, Pop, Slide Left, Typewriter or Pulse).
- **Arrow**: eight directions, adjustable stroke width and color.
- **Image**: a JPG, PNG, GIF or WebP, such as a logo.

Use `M` to open the audio menu and add a track. Listen with the narration playing so you can set the music low enough to hear each word.

The **Cursor** facet restyles the pointer from step 2. Every tool is listed in [Editing & timeline](../editing-timeline.md).

## 7. Burn in captions

In the **Transcript** facet, click **Captions** and turn on **Show captions**. They are drawn live from the transcript, so the cuts from step 5 carry over with no extra step. Set the font, size, bold, color, background plate, position, and 1 to 12 words per line. Check the placement in the preview after any change of shape.

To let viewers switch subtitles on and off, use **Export SRT** or **Export VTT** in the caption controls. Turn off visible captions before exporting the video to avoid showing the text twice. An agent can save the same formats with `exportCaptions`.

## 8. Export

Start with 1080p for a product demo. Check the output dimensions after cropping or changing the layout. Choose **Source** if you want to base the resolution on your clips.

**Export.** Click **Export** in the top bar:

- **MP4** — quality **720p**, **1080p**, or **Source**; frame rate 24 / 30 / 60 fps; codec **H.264**.
- **GIF** — frame rate 15 / 20 / 25 / 30 fps, size Small / Medium / Large / Original, and a **Loop** toggle.

There is no watermark. To export another shape, change the format and export again.

Play the exported file. Check the framing, the last subtitle and the transitions between recorded and generated speech. For a scripted export, use the [command line](../cli.md#native-cli).

Keep the `.openscreen` file and all its source media together. The project saves automatically. Export a separate copy to share.

## Publish the file

OpenScreen does not host your video, create share links or count views. Upload the exported file wherever your audience watches it.
