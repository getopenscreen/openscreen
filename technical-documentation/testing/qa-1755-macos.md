# macOS QA for OpenScreen #1755

Evidence is pending. Base `ce663c121ca41be546782f9b4299b10aeffe775d` and head `3dfa080063724bb2630dc23462438ae98fd70019` were identified. Neither revision ran in Electron on this attempt.

Leased `mac` (arm64, macOS 27.0.1, build 26A434). SSH succeeded as `rusuban`. The console owner and sole interactive login were `m1`. The authorized account's `launchctl print gui/<uid>` failed with status 125, and this worker had no approved computer-use tool exposed. App visibility and control could not be checked. The lease was released.

Inspected the arm64 archives for the [base diagnostic run](https://github.com/getopenscreen/openscreen/actions/runs/48299440126) and the [head diagnostic run](https://github.com/getopenscreen/openscreen/actions/runs/48309043616). Each contained diagnostic scripts, documentation and the standalone ScreenCaptureKit helper. Neither supplied an Electron build or the compositor. Building was deferred because the authorized GUI session was unavailable.

## Retry

Provide an isolated, interactive macOS session logged in as the leased test account, with approved computer-use for screenshots and input and Screen Recording permission for OpenScreen. Confirm app visibility and control. Supply exact-revision macOS apps or build both revisions in the leased worktree with full Xcode, pinned Node/npm, Rust, the Swift helpers, LGPL FFmpeg and the native compositor.

Using the [stored-project fixture and proof plan](https://github.com/getopenscreen/openscreen/blob/qa/1755-1238/technical-documentation/testing/qa-1755.md), run native editable cursor capture through Studio preview and MP4 export, including auto-hide. Compare the cut and control at 2.000 and 2.300 s to reproduce the early snap on base and verify the hold on head. At 2.400 s verify the raw endpoint and compare preview and MP4 at preview size. Compare decoded frame hashes across both full unaffected exports. Repeat matched normal and heavy workloads and record median export time, preview FPS, frame time, seek latency, CPU/GPU usage and dropped frames. Apply the ±5% gate to export time and preview FPS. All of these checks were skipped and no measurements were collected.
