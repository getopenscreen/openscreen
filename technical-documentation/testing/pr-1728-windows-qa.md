# PR #1728 Windows QA

December 10, 2026. Reserved windows-qa guest, Windows 11 build 26100.1742, VirtualBox Graphics Adapter (WDDM), unlocked console session 1 under the authorized `rusuban` account, 1024×768. The approved desktop adapter captured the guest and opened Studio with real pointer input. GPU telemetry was unavailable through the remote account.

| Arm | Commit | Windows x64 artifact SHA-256 |
| --- | --- | --- |
| [Base build](https://github.com/getopenscreen/openscreen/actions/runs/48437271045) | `357ccfaabc57d652aae5098ac70c0f22fa0861c6` | `a8abc407537047ed960046bc6592b36abd9a3872c1f5a0218e35bba1fc064b6f` |
| [PR build](https://github.com/getopenscreen/openscreen/actions/runs/48437171860) | `e417c09a93285c5120c4ae0f268016b58f9439f7` | `7c9e5d5677372e37e0a6eeeaaae54462d33e46607bdd86f9837f32bfcdfe6742` |

Both archive digests matched GitHub on the guest. The full x64 app payloads were unpacked side by side in the leased worktree. The base compositor addon SHA-256 was `a6993b01e460bc2822f37d47331e593ed238b50c90159bb35cf95ddc40638612`. The candidate addon SHA-256 was `918f54e2ac317588a82857ded65e5fe098d0dddacf78750bfd9288df7178672e`.

The fixture uses a continuous blue 640×360 H.264 screen video and a 320×180 H.264 camera video with red frames until 2 s and white frames from 8 to 10 s. The unaffected reference starts at 0 s. The staged regression variant trims 0–5 s so its first cut starts in the gap.

The pre-existing OpenScreen window displayed `hwdevice_ctx_init: -1313558101 (Unknown error occurred)` in its MP4 export dialog. Both exact builds independently returned the identical error from `compositor.exportMulti` when invoked through their Electron CLI on the unaffected reference over SSH. Those CLI probes are diagnostic. The GUI candidate was launched from the extracted payload with an isolated user data directory and content protection disabled for the test session.

On the exact candidate in the interactive console, I opened Studio from the HUD, used Ctrl+O → Browse files and opened the unaffected reference. Studio showed a 10-second timeline and “Preview unavailable on this machine,” with the same `hwdevice_ctx_init: -1313558101` error directly on the preview. Export → Export MP4 at 1080p60 reached the native save dialog. The desktop adapter timed out while entering the output path.

Windows proof remains incomplete. The camera-gap A/B, unaffected decoded pixel identity, same-instant preview/export agreement and heavy workload measurements remain pending. No qualifying export time, frame rate, frame time, seek latency, CPU/GPU utilization or dropped-frame data were collected.
