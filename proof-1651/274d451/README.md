# Proof for #1651 on head 274d451

**Head** 274d45145eeb0f3cb51d8646ecf71688d06b0ead against **base** main d1711a01 (its merge base). Same method, source and scenes as [../bc2b645/README.md](../bc2b645/README.md), rerun from scratch.

## Verdict: fail

**The cut stall is gone and export passes. The auto-focus framing after a cut is now worse than on bc2b645.**

- **Cut stall: fixed.** Crossing a cut on a 1-hour track costs 0.001 ms, against 77 to 78 ms on base and 81 to 88 ms on bc2b645.
- **Auto-focus: regression.** A zoom that runs across a cut is framed up to **68 px** further from the pointer than on base, for about 1.8 s after the cut. On bc2b645 the gap was 17 px.
- **Edit moving the playing chain's start: worse than base.** It costs 90 to 126 ms on the render thread on a 1-hour track. Base pays 0 ms, because its track does not depend on the scene.

## Setup

- **Host:** this Windows 11 machine, headless with no window, D3D11, like the earlier proofs. The machine was busier this time, so absolute export times run about 35 % higher than on bc2b645. Base and head were measured alternately, so they share that load.
- **Source:** `recording-1777976916364.mp4` (19.7 s, 1080p, a lot of cursor motion), with the same scenes as bc2b645:
  - single: 0 to 18.8 s;
  - cut: 1.0 to 5.0 s, then 11.0 to 18.5 s, with the cut at output frame 120;
  - heavy: zooms at 2 to 4.5 s and 12 to 17.5 s.
- **1-hour track:** that recording's telemetry tiled to 3611 s (`tile.py`).
- **Harness:**
  - `run.sh` and `proof_1651.rs` are unchanged;
  - `proof_cache.rs` was appended to `live.rs` in the proof worktree only. It drives the PR's real `SmoothedCursors`, `Scene::cursor_breaks` and `active_breaks` the way `render_thread` does on each turn: prebuild, then `smoothed` or `upgrade`;
  - `proof_follow.rs` reads the camera target `follow_at` on each side.

## Results

| item | result |
|---|---|
| Pixel-identical export, no cut | **Pass.** 564 of 564 RGBA frames are identical, and the decoded MP4 framemd5 is identical (`single-compare.txt`). |
| Cursor at the cut | **Pass.** At frame 120 head is 0.0 px from the pointer and base is 34 px off (`follow-vs-pointer.txt`, cursor columns). |
| Cut, light scene | 50 of 345 frames differ (120 to 168, and 187), each within one cursor box. This is the same as bc2b645. |
| Heavy scene, manual focus | 10 frames differ (120 to 129), each cursor-sized. |
| Heavy scene, auto focus | **Fail**, see below. |
| Export time | **Pass.** 9 exports per side, medians: heavy cut 1.5610 s on base and 1.5787 s on head (+1.1 %); light single 2.2822 s and 2.2736 s (−0.4 %). See `export-times.txt`. |
| Per-cut preview stall and scrub | **Pass**, see below. |
| Per-turn overhead | 0.4 µs per render turn with 1 or 2 clips, 1.9 µs with 20 clips, 26 µs with 200 clips, for `cursor_breaks` plus `prebuild`. |
| Preview frame rate in the real app | **Not run**, see the last section. |
| Preview against export at a cut | **Shown in code, not run.** |
| `cargo test --release --lib`, head | **Pass.** 545 passed, 0 failed. |

### Cut cost on a 1-hour track (`cache.txt`, `base-cost.txt`)

Each cell is the time spent on the render thread.

| case | base | head |
|---|---|---|
| Cut crossed in playback, 2, 4 or 6 chains with no overlap | 77 to 78 ms | at most 0.001 ms |
| Cut crossed before the worker finished (just after load), no overlap | 77 to 78 ms | at most 0.014 ms |
| Scrub over a cut, x40 | 0 ms | at most 0.001 ms |
| 6 chains that overlap in pairs (2 tracks), crossed in playback | 77 to 78 ms | 0.28 to 0.33 ms |
| Same, scrubbed | 0 ms | mean 0.48 ms, worst 2.6 ms |
| Same, crossed before the worker finished | 77 to 78 ms | worst 95 ms, once |
| First load of a file | about 80 to 100 ms | 90 to 98 ms, the same cost |
| Smoothing change | about 80 to 100 ms | 88 ms, the same cost |
| Edit moving the playing chain's start | **0 ms** | **90 to 126 ms** |
| Edit elsewhere in the timeline | 0 ms | 0.003 to 0.007 ms (a track that still serves the chain stands in) |

- **Reading the numbers.** The cut stall and the scrub slowdown are gone. Overlapping chains add up to 2.6 ms on a scrub, well inside one 16 ms frame.
- **What remains.** Load and smoothing changes cost what they cost on base.
- **The edit case is worse than base.** It is a single stall per such edit, during editing and not during playback, and it scales with the length of the recording: about 0.5 ms on the 20 s take.
- **One measurement to discard.** The "trimming the other chain's end by 1 s" row of `cache.txt` (89.5 ms) is a harness artifact. The previous step had moved the playing chain to 605 s, so that row also moved it back.

### Auto-focus zoom after a cut

- **Reference:** a render at smoothing 0, which frames the zoom on the raw pointer. Base and head give identical frames at smoothing 0 (0.00 px apart at every frame), so the reference is the same for both sides (`autofocus-shift-rawbase.txt`).
- **Measure:** the phase-correlation shift of the whole frame against that reference.

| frame | base off the reference | head off the reference |
|---|---|---|
| 126 | 1.2 px | 6.5 px |
| 130 | 11.6 | 41.8 |
| 140 | 24.4 | 87.8 |
| 150 | 26.2 | 94.6 |
| 175 | 14.2 | 82.6 |
| 180 | 42.1 | 21.8 |
| 200 and after | within 0.7 px of each other | |

- **Over frames 120 to 180:** the mean is 33 px on base and 50 px on head. Head is up to 68 px worse, and closer than base on 16 of 61 frames.
- **By eye:** `autofocus_f150.png` stacks the reference, base and head at frame 150. Head is visibly panned further.
- **Where it does not come from:** the camera target alone, `follow_at`. Its mean distance to the pointer over frames 120 to 210 is the same on both sides (111.5 px on base, 111.0 px on head), and it starts on the pointer at the cut, at 0 px against 101 px on base (`follow-vs-pointer.txt`). The extra pan therefore comes from later in the auto-focus camera path, not from the smoothed track.
- **Against the fix worker's own numbers:** it reported "never more than 0.5 px further than base". That is not what the rendered frames show.

### Preview against export at the same instant

- **Shown in code, not run.** Preview and export pick the same breaks:
  - export: `timeline_walk.rs` smooths with `Scene::cursor_breaks(clip).active_set()`;
  - preview: `live.rs` installs the track for the same `active_set()` (`active_breaks`), or a stand-in that `serves` the active chain with identical positions.

### What could not run, and why

- **Preview frame rate, time per frame, seek latency, CPU/GPU and dropped frames in the real app, and a preview frame against an export frame.** Each of these needs the app's window:
  - the mac has no GUI session for rusuban: it was leased and checked, and the console belongs to another user (card #1521);
  - the Linux laptop is offline;
  - the Windows host is the owner's desktop.
- **Measured off the app instead:** the render thread's cost per cut and per turn, on the PR's own code.
