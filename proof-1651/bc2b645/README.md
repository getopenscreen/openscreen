# Proof for #1651 on head bc2b645

**Head** bc2b645ba06048a294bb8d4307f97562718a874f against **base** main d1711a01 (its merge base). Same method as [../975a248/README.md](../975a248/README.md), rerun from scratch.

## Verdict: fail

**The export side passes. The cache does not remove the cut stall on preview, and scrubbing over a cut gets slower than on base.**

- **First crossing of each cut still stalls.** On a 1-hour track it costs 81 to 88 ms, about 5 frames at 60 fps.
- **Scrubbing over a cut gets slower.** Base pays 0 ms there. Head pays 4 to 5 ms per crossing, even when the track is already cached: the cache hands out a clone of a 20 MB track.
- **More than 4 cuts brings the full stall back.** The cache keeps only 4 tracks, so with 6 clip chains every crossing costs 80 to 89 ms, on every pass.
- **Auto-focus moves further from the pointer.** A zoom that starts after a cut is framed up to 17 px further from the real pointer than on base, for about 1.8 s. It is a change, not a fix.

## Setup

- **Host:** this Windows 11 machine, headless with no window, D3D11, like the earlier proofs.
- **Source:** a real 19.7 s 1920x1080 recording at 56 fps with a lot of cursor motion (`recording-1777976916364.mp4`).
  - The 32 s recording used before is gone. A 35 s recording was tried first, but its cursor never moves, so it proved nothing.
  - Because the source is shorter, the scenes are scaled down:
    - single: 0 to 18.8 s;
    - cut: 1.0 to 5.0 s, then 11.0 to 18.5 s. The cut falls at output frame 120;
    - heavy: zooms at 2 to 4.5 s and 12 to 17.5 s.
  - Everything else is as before: 1080p at 30 fps, smoothing 0.5.
- **1-hour track:** that recording's telemetry, tiled to 3600 s.
- **Harness:** the files in this folder. `proof_cache.rs` was appended to `live.rs` in the proof worktree only, so it times the PR's real `SmoothedCursors`.

## Results

| item | result |
|---|---|
| Pixel-identical export, no cut | **Pass.** 564 of 564 RGBA frames are identical. The decoded MP4 framemd5 is identical too. |
| Cursor at the cut | **Pass.** At frame 120, head is 0.0 px from the raw pointer and base is 32.9 px off. Afterwards both trail with the normal spring lag (`cursor-centroids.txt`). |
| Cut, light scene | 50 of 345 frames differ, frames 120 to 168 and 187. Every diff fits one cursor box. |
| Heavy, manual focus | 10 frames differ, 120 to 129, each cursor-sized. |
| Heavy, auto focus | **Changes the framing.** Frames 120 to 338 differ, see below. |
| Export time | **Pass.** Heavy cut: median 1.1305 s on base, 1.1285 s on head, −0.2 %. Light single: 1.7099 s and 1.7053 s, −0.3 %. 9 exports each (`export-times.txt`). |
| Per-cut preview stall | **Fail**, see below. |
| Preview frame rate in the real app | **Not run.** |
| Preview against export at a cut | **Shown in code, not run.** |
| `cargo test --release --lib` | **Pass.** 541 passed, 0 failed. |

### Per-cut stall on a 1-hour track

Measured in `cache.txt` and `base-cost.txt`. Each cell is the time spent on the render thread when a clip chain becomes active.

| case | base | head |
|---|---|---|
| Playback, first time through a cut | 82 to 100 ms (re-smooth at every auto-advance) | 81 to 88 ms |
| Playback, later passes, at most 4 chains | 82 to 100 ms | 4.0 to 4.9 ms |
| Playback, 6 chains, every pass | 82 to 100 ms | 80 to 89 ms (cache of 4 evicted) |
| Scrub back and forth over one cut | 0 ms (same file, no reload) | mean 4.6 ms, worst 5.4 ms |
| Scrub over one cut, 6 chains | 0 ms | mean 8.2 ms, worst 85 ms |

- **Where the hit cost comes from:** `get_or_build` returns `entry.1.clone()`, and `set_cursor` then drops the previous track. That is a copy of roughly 20 MB of 240 Hz samples for an hour of footage.
- **What would remove it:** hand out an `Rc`/`Arc` of the track instead of a clone, and pre-build the next chain's track off the render thread, as the clip prefetch already does for decoders.

### Auto-focus zoom after a cut

`autofocus-shift.txt` gives the phase-correlation shift of the whole frame against a smoothing-0 render, which frames the zoom on the raw pointer.

| frame | base off raw | head off raw |
|---|---|---|
| 126 | 1.2 px | 2.6 px |
| 130 | 11.6 | 18.8 |
| 140 | 24.4 | 40.2 |
| 150 | 26.2 | 43.4 |
| 175 | 14.2 | 31.4 |
| 180 and after | same as head within 0.04 px | |

- **Cause:** the restarted spring starts at rest on the pointer. The real pointer is moving fast, so the smoothed cursor trails it more than base's spring, which was already moving. The auto-focus follows that cursor.
- **Reading:** this is not the zoom matching the real pointer. It is a temporary framing change of up to 17 px more than base, which settles about 2 s after the cut. The earlier proof's 8 px shift for the whole span does not appear on this source.

### What could not run, and why

- **Preview frame rate and preview against export in the real app.** Both need the app's window open. These rules allow no window on a person's desktop:
  - the Windows host is the owner's desktop;
  - the mac needs a GUI session for rusuban (card #1521);
  - the Linux laptop is offline.
- **Shown in code instead:** preview and export restart the spring at the same instant. Both call `Scene::cursor_break_for_clip(i)` and `smoothed_with_breaks(smoothing, [break])`:
  - preview: `live.rs`, `cursor_breaks`;
  - export: `timeline_walk.rs`, `clip_break`.
- **Measured off the app instead:** the preview's cost per cut is timed on the PR's own `SmoothedCursors`, not as frame rate in the app.
