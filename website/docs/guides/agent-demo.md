---
id: agent-demo
title: Make a product demo with your agent
sidebar_label: Demo with an agent
description: "Use OpenScreen to plan a demo, edit narration, add an avatar and export an MP4 with your agent."
---

# Make a product demo with your agent

Start with one task a viewer can repeat. In the homepage film, that’s turning a photo into a palette and sharing it. You can also [record the demo yourself](./product-demo-video.md) and skip straight to editing.

## Give your agent a brief

> Open Nuance in the demo workspace. Show how to drop in a photo, adjust one color and copy the share link. Write a three-shot script, then record the steps. Add my voice and avatar. Zoom in as I explain each action. Before any paid generation, show me what you’ll send and wait for my approval. Save a 1080p MP4 locally.

## Connect OpenScreen

In your agent’s MCP settings, add the executable `openscreen-mcp` (`openscreen-mcp.exe` on Windows) as a local stdio server. Replace the example path with the absolute path to your projects folder. Omit `--allow-edits` for read-only access.

```sh
openscreen-mcp --projects-dir "/path/to/projects" --allow-edits
```

Your agent needs separate tools to operate and record the app. It can also import an existing take. Close the project in the editor and keep the original files in place.

For paid requests, the standalone stdio server reads `FAL_KEY` or `FAL_API_KEY` from its launch environment. The desktop app can use its saved key. Keep keys out of prompts and tool arguments. After reconnecting, create a new checkpoint before editing.

## From recording to MP4

1. **Prepare the cut.** Ask the agent to create a project with `createProject`, save a checkpoint with `createCheckpoint` and import the capture with `importRecording`. For spoken footage, `transcribeClip` uses an installed Whisper model locally.

2. **Edit the script.** Read `getNarration` and pass its `revision` as `expectedRevision` to `editNarration`. A `write` in `overtype` mode uses existing time. Use `insert` to hold the frame. Preview the first line with the current project ID and revision.

    ```json
    {
      "projectId": "demo",
      "expectedRevision": "<revision>",
      "preview": true,
      "edit": {
        "op": "write",
        "mode": "insert",
        "target": {
          "start": 0,
          "end": 0
        },
        "text": "Let's turn a photo into a palette."
      }
    }
    ```

    Remove `preview` to save. Read the updated offsets, then use `setMedia` to request voice and camera for the passage. To keep existing speech, set `voice: false` and `camera: true`.

3. **Choose a presenter.** Use your own steady, front-facing take. Pass its absolute MP4 path as `avatarReference.videoSamplePath` for this request. A WAV reference is optional for voice cloning. Only use faces and voices you have permission to reproduce.

4. **Review the plan.** Call `reviewNarration` locally. Check missing settings, cache hits, `paid` and which samples were chosen. For `generateNarration` send the same reference and latest `reviewId`. Only set `allowPaid: true` after explicit approval. If the script or files change, review again. [What fal receives](../voice-and-avatar.md#review).

    If `ready` is `false`, follow `setup` and repeat the review. With `avatarReference`, check `videoUsed` and `voiceSampleUsed` to see whether your samples were selected.

5. **Watch the result.** Run `validateDocument` then `exportVideo`. Listen through each pause and watch the presenter when a zoom starts. If only the camera needs work, keep the voice track. Use a new absolute `outputPath` ending in `.mp4`. Export uses only media already in the project.

:::note
Use absolute paths to a local MP4 (up to 128 MiB) and optionally a WAV in `avatarReference.voiceSamplePath` (up to 16 MiB), each 1–60 seconds. A usable webcam take takes priority. Lip-sync samples up to eight seconds of footage per passage, so gestures can repeat on long lines.
:::
