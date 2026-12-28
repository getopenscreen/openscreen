# OpenScreen roadmap

Make it easy to show what you built. Record a product yourself or ask the agent already working on your project to make the demo. Either way, keep an editable project and a video you can open on your own machine.

OpenScreen is free and open source under the [MIT license](LICENSE). See [Releases](https://github.com/getopenscreen/openscreen/releases) for downloadable builds and the exact features in each one. The priorities below are reviewed as people try the software on Windows, macOS and Linux.

## What you can try in the native builds

| Goal | Start here |
| --- | --- |
| Show one feature quickly | [Record a window](website/docs/recording.md), guide the viewer with automatic zooms, adjust the cut and [export locally](website/docs/export.md). The desktop apps share the editing and rendering engine. |
| Make a demo from a project chat | [Give a compatible agent the brief](website/docs/guides/agent-demo.md). The agent needs its own way to operate the app. It can use OpenScreen over MCP to capture a window, checkpoint edits, frame the important clicks and inspect the exported MP4. |
| Revise the explanation | [Edit the timeline](website/docs/editing-timeline.md) or work from the [transcript](website/docs/captions.md). Review changes before generating a replacement line. |
| Present on camera | [Add narration or an avatar](website/docs/voice-and-avatar.md) using an authorized reference. Review what will leave your device and what it will cost. External services are optional and may charge for generation. |
| Create a custom effect | [Off-Menu effects](website/docs/effects.md) let an agent write a shader for a visual treatment beyond the built-in controls. Check the same moment in preview and export. |

## Where we are focusing next

### A recording you can rely on

- **Long sessions.** Follow a recording through the last audio packet and check that the finished MP4 opens, seeks and stays in sync. Track [the report about export stopping at the audio stage](https://github.com/getopenscreen/openscreen/issues/1726).
- **Native capture.** Test window selection, cursor tracking, camera layout and audio on real desktops. Check screen scaling, multiple monitors and changes of focus during a take.
- **Performance you can reproduce.** Use the same input project and export settings across builds. Report the machine, capture backend, dropped frames, output quality and elapsed time together.

### A demo an agent can finish

- Start from the feature in the current conversation. Check the installation, permissions and available tools before touching a window. Make the next step clear if setup requires a restart.
- Give the author a short plan, a checkpoint they can return to and a local file they can inspect. Test the handoff from agent to editor and back with multiple MCP clients.
- Keep the author in control of their face, voice and budget. Show the proposed text, destination and estimated cost before any paid generation. Preserve the original take when a line needs another pass.

### A faster second take

Make it easier to find a moment, replace one shot and reuse a visual choice across the rest of the demo. Check that the original timing, cursor, camera and captions still agree after each edit.

## Community work under review

The [native integration proposal](https://github.com/getopenscreen/openscreen/pull/1862) brings several requests together. Check its status and the release notes before relying on any of these changes in a particular build.

- **During recording** — [mark a moment](https://github.com/getopenscreen/openscreen/issues/1551), choose whether to display keys and control where the countdown appears.
- **While editing** — [find silent sections](https://github.com/getopenscreen/openscreen/issues/1552) and review cuts before applying them.
- **Camera and sound** — test local background removal and echo cancellation on different hardware.
- **Desktop integration** — improve PipeWire capture and Hyprland support on Linux, and check Persian and right-to-left layouts across all three desktop apps.

## Open requests

These are proposals from users. The linked discussions hold the latest scope, evidence and tradeoffs. There are no delivery dates attached.

| Workflow | Discussion |
| --- | --- |
| Find and reuse previous work | [Manage projects in one library](https://github.com/getopenscreen/openscreen/issues/1837) |
| Use an existing transcript | [Import SRT subtitles](https://github.com/getopenscreen/openscreen/issues/1365) |
| Match loudness across takes | [Normalize audio to a loudness target](https://github.com/getopenscreen/openscreen/issues/1853) |
| Direct the viewer’s attention | [Control camera transitions](https://github.com/getopenscreen/openscreen/issues/1854), [apply effects across zooms](https://github.com/getopenscreen/openscreen/issues/1857) and [isolate an area](https://github.com/getopenscreen/openscreen/issues/1863) |

## Help choose the next improvement

[Find an existing issue](https://github.com/getopenscreen/openscreen/issues) or [open a report](https://github.com/getopenscreen/openscreen/issues/new/choose). Tell us what you wanted to show, where the flow broke and what would have saved a retake. A short reproduction with demo data helps us verify the fix.

For capture and export, include the build, OS, display scale, GPU, source type, duration and output settings. For an agent workflow, add the client, the last successful step and whether OpenScreen was already installed. Remove private content, API keys and credentials before sharing anything.
