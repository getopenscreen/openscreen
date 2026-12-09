# OpenScreen #1704 review and X11 fixture

Reviewed head 834baf233a2462636e1991db4225edd41ee8d587 against 7949d409335c207508ea3abea48cd03183f4a9b3. The only unresolved review thread asks for the native capture-to-export pass. Its cited 19a2681 head is historical. The current head includes smoothing, preview cache and export walker changes, so the earlier #1651 trim pass does not cover it. The exact-head proof remains pending. [Review thread](https://github.com/getopenscreen/openscreen/pull/1704#discussion_r4736591829)

## Size and proposed split

The PR changes 601 lines across five files. Even excluding inline Rust test hunks, it changes 375 lines, above the 300-line gate. Extract the shared cursor cut correction from cursor.rs first, including its final ordering, outgoing spring, visibility and inactivity handling and focused regressions. The file accounts for 74 production lines with inline tests excluded, including two helper methods needed only by the follow-ups. Leave those methods with their callers. Use 4dd8b9c5 as the starting point and carry the later correctness changes into the extraction. The original 36-line commit alone omits those follow-up fixes.

Keep the live cache budget, prefetch and sidecar reload work in a dependent follow-up with the atomic MCP sidecar write. Keep scene break grouping and the export walker changes together with any preview consumer updates they require, and remeasure the dependent diff. Validate preview/export parity at each proposed boundary and check cache and sidecar cases on the follow-up.

## Fixture handoff

From a checkout containing this directory, generate the files on the leased machine so the source paths are native absolute paths. Use fresh directories within the worker workspace. FFmpeg needs the libx264 encoder.

```sh
node tests/fixtures/cursor-post-telemetry/generate.mjs "$RUSUBAN_WORK/fixture" "$RUSUBAN_WORK/profile"
```

Launch each build with its own isolated user-data directory, using the existing `--user-data-dir` launch pattern in tests/e2e/gif-export.spec.ts. Generate profiles separately. The in-app Open Project list reads `userData/projects/*.openscreen`. Selecting a project passes its ID to the document service, which loads and validates the file, relinks media and grants access to the resolved media. This path bypasses the Browse action and its native file chooser. Check it in the actual app once the interactive session and computer-use controls are available.

The fixture uses a 4-second 480×270 H.264 source and 61 cursor samples ending at source 2.0 s. The last movement starts at 1.9 s and the raw endpoint is (0.9, 0.5). The cut project plays source 0–2.4 s, then 2.5–3.5 s. The control ends after the first clip. Smoothing is 0.5 and auto-hide is off.

- On base and head compare the cut project with the control at timeline 2.000 and 2.300 s. At head the earlier clip should hold the same smoothed position as the control.
- On head inspect the first frame of the second clip at timeline 2.400 s (source 2.500 s). Expect the raw endpoint. Inspect these instants in the app preview and in the exported MP4 displayed at preview size.
- Compare decoded frames from base and head exports of the control as a compact reference. Run the required heavy-case preview and export timing proof separately. The compact fixture does not exercise acquisition, hardware or heavy workloads.

Local Windows validation decoded all 120 frames with FFmpeg (247,671-byte MP4) and migrated and parsed both project files with the repository schema. Both resolved to the generated media and its sidecar. Project-picker behavior was traced in source and awaits runtime verification. No desktop was accessed on this run. The prior Linux SwiftShader run reported 335 MB free and could not record. Native capture, real Electron preview and export, timing, Wayland, hardware capture, GPU, Windows desktop and macOS desktop checks remain pending.
