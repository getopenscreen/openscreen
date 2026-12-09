# PR #1416 Vivobook X11 verification

Partial proof. Tested base `e0a5f4b0f9fe431ea83f8525f558777e2134a034` and head `767c7beb5c2d249267f3ece96e5be474e6e490c6` in the leased 1280×720 X11 session on Vivobook. Screenshots and XTEST input reached the actual Electron app. Physical Wayland and hardware GPU checks were skipped because the reservation covered isolated X11 with software rendering.

| Check | Base | Head |
| --- | ---: | ---: |
| Short reference MP4 export wall time, single run | 15.08 s | 15.09 s |
| Decoded output frames at 1752×1080 | 362 | 362 |
| Ten-second capture frames, helper-reported drops | 565, 0 | 602, 0 |
| Mean capture encode time reported by the helper | 7.99 ms | 4.91 ms |
| Helper cursor samples, ten-second capture | 233 | 249 |
| Capture command CPU time, user plus system, including startup | 8.20 s | 6.27 s |

Both CLI exports ran in Electron 43.4.1 with the same cached Nix compositor and explicit Mesa lavapipe driver. The reference was a six-second native screen recording produced during this run. FFmpeg `framemd5` output matched in full, SHA-256 `65a879d0ff248c77b5808162a03bf51124ae242568db0ccf01bab9999fb14d24`. On head, the editor at 0:00 and the first exported frame scaled to preview size showed the same wallpaper, rounded inset and cursor position. The editor displayed its CPU-rendering advisory. The source was largely static, so this comparison provides only a first-frame composition check.

Both capture commands used Electron 41.2.1, the same cached helper and software encoding. Head logged no X11 fallback start. The earlier approximately 47% capture CPU increase was reported for the old sampler running alongside a helper that already supplied cursor data. The current head checks for helper samples after one second, and the sampled head take used the helper track. The one idle capture pair does not quantify the fallback path or establish that CPU stays within a particular margin. The author reported separate Xvfb sampler-only measurements of 0.2% idle and 8.2% moving after the revision. Button events can still trigger their own position queries beyond the periodic 10 Hz motion budget.

Targeted Vitest checks passed, 162 across 14 files. The ten open review threads cover the requested-versus-negotiated cursor-mode gate, two idle-hold ordering problems, button events suppressed during query backoff, failed movement queries needing new motion to retry, split stdout motion headers, and four documentation qualifications about monitor geometry, sidecar availability, motion frequency and METADATA. The source confirms the relevant gating, async ordering, retry and chunk-handling conditions. Treat the two idle-hold reports as related ordering cases. The README should describe the negotiated portal case and the zero-sample condition.

The zero-helper cursor path, motion and click timing parity, heavy preview and export performance, preview FPS, seek latency and GPU utilization remain unverified. Keep evidence incomplete. The open threads and production diff size (873 changed lines across 10 files excluding docs and tests) independently block unattended merge.
