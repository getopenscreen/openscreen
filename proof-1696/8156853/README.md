# Proof for #1696 on head 8156853

**Head** 8156853fba92f89b643057df5a6f80e813225f48, rebased on **base** main 5349148cb422bc7e18e96152bbcc96ed68f9d251. Same source, scenes and harness as [proof-1651](https://github.com/getopenscreen/openscreen/tree/proof/1651-cursor-breaks/proof-1651/156c952).

## Verdict: pass, on a CPU-only real app

**Nothing moves on the reference project.**

- **Export:** pixel-identical, base against head, in the harness (every RGBA frame) and in the real app (byte-identical MP4).
- **Export time:** within ±2 % in the harness and in the real app, heavy case included.
- **Preview frame rate in the real app:** −1.2 % (median), inside ±5 %.
- **Preview against export at the same instant:** same zoom, framing and cursor.
- **Limit:** the real app ran on Linux with software Vulkan (lavapipe), at about 12 fps. No GPU is reachable for the rusuban account on vivobook.

## Results

### Export harness (this Windows machine, D3D11, headless)

`proof_1696.rs` is `proof_1651.rs` renamed, copied into `tests/` of a base and a head worktree only. `run.sh` alternates base and head.

| item | base | head | result |
|---|---|---|---|
| RGBA frames, single 0–18.8 s | 564 | 564, 0 differ | **Pass** (`compare.txt`) |
| RGBA frames, cut 1–5 s + 11–18.5 s | 345 | 345, 0 differ | **Pass** |
| RGBA frames, heavy cut (zooms, blur, shadow, motion blur) | 345 | 345, 0 differ | **Pass** |
| MP4 framemd5, single and heavy | | identical | **Pass** (`mp4-framemd5.txt`) |
| Export time, heavy cut, median of 9 | 1.4189 s | 1.4130 s | **Pass**, −0.4 % |
| Export time, light single, median of 9 | 2.1651 s | 2.2049 s | **Pass**, +1.8 % (mean +0.5 %) |

Raw times: `times.txt`, `export-times-raw.txt`.

### Real app (vivobook, Linux)

- **Builds:** `nix build .#openscreen` of base and of head, on vivobook.
- **How it ran:** Xvfb, Mesa lavapipe, a private profile. Scripts in `real-app/` (`real.sh` drives the whole run).
- **Scene:** the heavy cut scene built through the app's MCP socket (`setup.sh`): trims 0–1, 5–11, 18.5–19.7 s, auto-focus zooms 1.8× and 1.6×, padding, blur, shadow, motion blur, cursor smoothing 0.5.
- **Order:** base and head alternated.

| item | base | head | delta |
|---|---|---|---|
| Preview frame rate, one playback across the cut, 4 runs (median) | 12.44 fps | 12.28 fps | **−1.2 %**, pass |
| Preview time per frame (median of the runs' medians) | 61.6 ms | 62.4 ms | same |
| Worst gap between 2 preview frames | 280–328 ms | 263–326 ms | same |
| In-app export, 1080p30, 3 runs | median 36.09 s, mean 36.46 s | median 36.03 s, mean 35.64 s | **−0.2 %** median, pass |
| In-app export file | | byte-identical to base, all 6 runs | **Pass** (`export-identity.txt`) |

Sources: `real-app/preview-fps.txt`, `real-app/export-times.txt`.

### Preview against export at the same instant

- **Instant:** ruler 0:11.5, which is output 4.5 s, inside the second auto-focus zoom.
- **Method:** the preview canvas as shown, against the in-app MP4 at 4.5 s scaled to the preview's size.
- **Result:** same zoom, framing and cursor position on head (`real-app/pve-head.png`, preview on top) and on base (`pve-base.png`).
- **Only difference:** the preview's "Running without a compatible GPU" notice, page text outside the picture.
- **Mean absolute luma difference:** 7.0 per 255 on base, 8.3 on head, from scaling and that notice.

### Rust tests (Windows, fixtures from the test headers, libopenh264)

- `still_screen_clip_start`: 2 passed.
- `export_timing`: 14 passed, 1 failed: `mp4_export_bounds_tail_recovery_and_reports_the_correct_source` ("No video frames were exported"). **It fails the same way on base main 5349148c**, so it is not from this PR. The PR body reports the same on Linux.
- CI on 8156853: every Rust job (Linux, Windows, macOS, macOS Intel) passes.

## What could not run, and why

- **A real GPU.** vivobook: the rusuban account has no access to the GPU, so only lavapipe. The owner's Windows desktop was not needed once vivobook ran the proof.
- **App-reported seek latency, CPU and GPU load, dropped frames:** the app exposes no counter for them.
- **The fix itself on a real ScreenCaptureKit recording with a cut in a still stretch:** no macOS GUI session for rusuban (card #1521). The reference project has no still stretch, which is why it must not move, and does not.
