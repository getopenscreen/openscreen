# Proof for #1651 on head 156c952

**Head** 156c9520087b30b446b5732c5cbf582784530240 against **base** main d1711a01 (its merge base). Same method, source, scenes and harness as [../274d451/README.md](../274d451/README.md), rerun from scratch.

## Verdict: pass, on a CPU-only real app

**Both regressions of 274d451 are fixed, and nothing else moved.**

- **Auto-focus after a cut: fixed.** The framing equals base to within 0.014 px on every frame. On 274d451 it was up to 68 px off.
- **Edit stall: fixed.** An edit that moves the playing chain's start costs 0.01 to 0.02 ms on the render thread, against 90 to 126 ms on 274d451.
- **Cut stall: still gone.** At most 0.001 ms per cut crossed on a 1-hour track, against 75 to 78 ms on base.
- **Export:** pixel-identical without a cut, and export time within 0.3 %.
- **Real app, measured for the first time:** preview frame rate +1.2 % and export time +1.2 % (mean), both inside ±5 %. Preview and export show the same frame after the cut.
- **Limit:** the real app ran on Linux with software Vulkan (lavapipe), at about 12.7 fps. No GPU was reachable (see the last section).

## Setup

- **Host for the export harness:** this Windows 11 machine, headless with no window, D3D11, like the earlier proofs. Base and head were run alternately.
- **Source:** `recording-1777976916364.mp4` (19.7 s, 1080p, a lot of cursor motion) with its `.cursor.json`, same scenes as before:
  - single: 0 to 18.8 s;
  - cut: 1.0 to 5.0 s, then 11.0 to 18.5 s, the cut at output frame 120;
  - heavy: zooms at 2 to 4.5 s and 12 to 17.5 s, blur, shadow, motion blur.
- **1-hour track:** that telemetry tiled to 3611 s (`tile.py`).
- **Harness:** the files here, unchanged from 274d451. `proof_cache.rs` is appended to `live.rs` in the proof worktree only.

## Results

| item | base | head | result |
|---|---|---|---|
| Export, no cut: RGBA frames | 564 | 564 identical | **Pass** (`single-compare.txt`) |
| Export, no cut: decoded MP4 framemd5 | 52fb8842… | 52fb8842… | **Pass**, identical (`single-mp4-framemd5.txt`) |
| Export time, heavy cut, median of 9 | 1.0998 s | 1.0972 s | **Pass**, −0.2 % |
| Export time, light single, median of 9 | 1.6658 s | 1.6635 s | **Pass**, −0.1 % |
| Cursor at the cut (frame 120), px off the pointer | 34.1 | 0.0 | the fix (`follow-vs-pointer.txt`) |
| Cut, light scene | | 47 of 345 frames differ (120 to 166), each within one cursor box (≤ 69×63 px) | expected: only the cursor moves |
| Heavy, manual focus | | 10 frames differ (120 to 129), cursor-sized | expected |
| Heavy, auto focus | | 47 frames differ (120 to 166), each cursor-sized | **Pass**: framing equals base |
| Auto-focus framing vs smoothing-0 reference, frames 100 to 340 | | at most 0.014 px from base | **Pass** (274d451 was up to 68 px worse) |
| Cut crossed in playback, 1-hour track, render thread | 75 to 78 ms | ≤ 0.001 ms | **Pass** |
| Cut crossed before the worker finished | 75 to 78 ms | ≤ 0.009 ms | **Pass** |
| Scrub over a cut ×40 | 0 ms | ≤ 0.021 ms | **Pass** |
| Edit moving the playing chain's start | 0 ms | 0.01 to 0.02 ms | **Pass** (274d451 was 90 to 126 ms) |
| Edit trimming the other chain | 0 ms | ≤ 0.016 ms | **Pass** |
| First load of a file / smoothing change | about 75 to 80 ms | 75 to 83 ms / 72 ms | same cost |
| Per-turn overhead (`cursor_breaks` + `prebuild`) | | 0.36 µs (1 clip), 1.25 µs (20), 26 µs (200) | negligible |
| Rust tests, CI on 156c952 | | Linux, Windows, macOS Intel pass; macOS arm64 fails `audio::…minus_one_dbtp…`, the same failure as main d1711a01 | unrelated |

### Real app (vivobook, Linux)

- **Builds:** `nix build .#openscreen` of base and of head, on the same machine.
- **How it ran:** Xvfb, Mesa lavapipe (the rusuban account has no access to the GPU), and a private profile.
- **Scene:** the harness's heavy cut scene, built in the editor through the app's own MCP socket (`real-app/setup.sh`):
  - trims at 0–1, 5–11 and 18.5–19.7 s;
  - auto-focus zooms of 1.8× and 1.6×;
  - padding, blur, shadow and motion blur;
  - cursor smoothing 0.5.
- **Order:** base and head were alternated.

| item | base | head | delta |
|---|---|---|---|
| Preview frame rate over one playback across the cut, 4 runs each (median) | 12.68 fps | 12.84 fps | **+1.2 %**, pass |
| Preview time per frame (median of the 4 runs' medians) | 59.9 ms | 59.6 ms | same |
| Worst gap between 2 preview frames | 252 to 323 ms | 266 to 290 ms | same |
| Gaps over 50 ms (frames slower than 20 fps) | 116 to 125 | 115 to 131 | same |
| In-app export, 1080p30, 345 frames, 3 runs each | median 35.09 s, mean 35.38 s | median 36.07 s, mean 35.80 s | **+1.2 %** mean (+2.8 % median), pass |

- **Sources:** `real-app/preview-fps.txt` and `real-app/export-times.txt`.
- **Reading the numbers:**
  - on lavapipe every frame is CPU-bound, so these numbers check for no regression and say nothing about real-GPU speed;
  - the cut stall scales with the length of the recording, and on this 20 s take it is under 1 ms on base too. The harness's 1-hour track above is where the stall shows.
- **Not measured:**
  - seek latency, CPU and GPU load, and dropped frames reported by the app: it exposes no such counters;
  - the time per frame above is the gap between preview paints in the renderer.

### Auto-focus after a cut

- **Reference:** a render at smoothing 0. Base and head give the same reference frames (0.0 px apart, `autofocus-rawref-base-vs-head.txt`).
- **Measure:** phase-correlation shift of the whole frame against that reference (`autofocus-shift-base.txt`, `autofocus-shift-head.txt`).
- **Result:** head and base are within 0.014 px of each other on every compared frame, 120 to 340 included. `autofocus_f150.png` stacks reference, base and head at frame 150.
- **Why:** 1f83a0b makes the camera read the unbroken track (`camera_samples`) on both sides, so only the drawn cursor restarts at the cut.

### Preview against export at the same instant

- **Instant:** ruler 0:11.5, 0.5 s after the cut, which is output 4.5 s, inside the second auto-focus zoom.
- **Method:** the preview is a screenshot of the canvas as shown (588×338). The export frame is the in-app MP4 at 4.5 s, scaled to that size.
- **Result:** the same zoom, the same framing and the same cursor position, on head (`real-app/pve-head.png`, preview on top, export below) and on base (`real-app/pve-base.png`).
- **Only difference:** the preview's "Running without a compatible GPU" notice, which is page text and not part of the picture.
- **Mean absolute difference:** 7.8 per 255 on head and 9.6 on base, from scaling and that notice.
- **Head against base export at 4.5 s:** 0.5 per 255.

### What could not run, and why

- **A real GPU.**
  - vivobook: the rusuban account is not in the `render` group, so only lavapipe;
  - mac: no GUI session for rusuban (card #1521);
  - Windows: the only Windows machine is the owner's own desktop, which this proof was told not to lease.
- **App-reported seek latency, CPU and GPU load, and dropped frames:** the app has no counter for them.
