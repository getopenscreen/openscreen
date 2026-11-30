# Proof for #1702 on head 20fce12

**Head** 20fce12fb4d4ad93cb19c19a48b5214d304311cb (credit in the preview, 3 output seconds under speed), rebased on **base** main c2471fd1.

## Verdict: pass on export, one open point on preview frame rate

- **Switch off:** the in-app export is byte-identical to base, heavy scene and sped-up scene.
- **Switch on:** only the last 3.0 s of output differ, on a project whose end plays at 2x.
- **Export time:** within ±0.2 % of base.
- **Preview against export, same instant in the credit window:** same credit, place, zoom and cursor.
- **Open:** 2 of 8 preview runs with the switch on dropped to about 12 fps. The other 6 match base. See [Preview frame rate](#preview-frame-rate).
- **Limit:** Linux only, CPU compositor (Mesa lavapipe). No GPU is reachable for the rusuban account on vivobook.

## Setup

- **Machine:** vivobook, Linux, Xvfb 1920×1080, lavapipe, a fresh profile per run.
- **Builds:** `nix build .#openscreen` of base and of head, on vivobook.
- **Source:** the reference take from the bench fixture: the first 20 s of `screen.mp4` (1080p60), `webcam.mp4` and its cursor track. It reaches the editor through the recorder's hand-off.
- **Scenes**, built through the app's MCP socket:
  - **heavy** (`setup.sh`): trims 0–1, 5–11 and 18.5–19.7 s, zooms 1.8× and 1.6×, padding, blur, shadow, motion blur, cursor smoothing. Same scene as proof-1696.
  - **fast** (`setup2.sh`): trims 0–1 and 5–11 s, the same zooms and effects, and **15–20 s at 2x**. That gives 10.53 s of output, and the last kept segment is partly sped up.
- **Driving:** CDP clicks on the real buttons: Export, the credit switch, 30 fps, Export MP4.
- **Scripts:** `scripts/`. Raw data: `out/`, plus `out/lease-1-results.txt` for the first lease, whose folder was removed when it lapsed.

## Export

| item | base | head | result |
|---|---|---|---|
| Heavy, switch off, 5 valid runs each: file md5 | `72b929be…` ×5 | `72b929be…` ×5 | **byte-identical** |
| Heavy, switch off, export time (median) | 36.80 s | 36.81 s | **+0.02 %** |
| Fast, switch off: file md5 | `eec2d8a4…` ×2 | `eec2d8a4…` | **byte-identical** |
| Fast, switch on, 4 runs: file md5 | | `c3577dcf…` ×4 | deterministic |
| Fast, switch on against off: decoded frames | 316 | 89 differ: frames 227–315 = 7.57–10.50 s | **last 3.0 s only** |
| Fast, switch on, export time (median) | 33.40 s (off) | 33.43 s | **+0.1 %** |

- **3 s of output under 2x.** On 2x footage, the old source-seconds window would have shown the credit for 1.5 s. Frame 226 (7.53 s) is the credit's first frame, at opacity 0.
- **The credit in the window:** `out/credit-window.png` shows the bottom-right corner at 7.0 s (none), 7.6 s (fading in), 8.2, 9.5 and 10.4 s.
- **Excluded runs:** heavy round 3 (base and head) and `fast-head-off-2`. The MCP scene was only half applied there (`out/round3-half-applied-scene.png`, and `fast-head-off-2` is 17.5 s long). That is a harness race on both builds. After it, `open.sh` waits 25 s before the scene instead of 15 s.

## Preview frame rate

The heavy scene, played once from 0 (about 12.5 s). `fps` counts the preview canvas's paints.

| | runs | median fps | median time per frame |
|---|---|---|---|
| base, switch off | 7 | 26.17 | 33.4 ms |
| head, switch off | 9 | 27.54 (+5.2 %, faster) | 33.4 ms |
| head, switch on | 8 | 25.66 (−1.9 %) | 33.4 ms in 6 runs, 54–56 ms in 2 |

- **Switch off, head matches base.** With the switch off, the preview builds the same scene from the same document as base, and the export is byte-identical. The +5 % is run-to-run noise on lavapipe: the median time per frame is the same, and the means are 26.5 and 27.5 fps.
- **Switch on: 2 slow runs.** `head-on-3` reached 12.27 fps and `head-on-10` 11.85 fps. The 6 other runs reached 25.5–29.0 fps.
  - In the heavy scene, the credit shows only over the last 0.3 s, the last kept segment. Yet both runs were slow from the first frame.
  - Only these runs close the export dialog (Escape) before playing. So the harness is the likely cause, but **that is not proven**.
  - The base cold first start (1.34 fps) is excluded.

## Preview against export at the same instant

- **Instant:** ruler 0:18.0, which is output 9.5 s, inside the credit window of the fast scene, switch on.
- **Method:** the preview canvas as shown, against the in-app MP4 frame at 9.5 s scaled to the preview's size. Done twice, on two leases.
- **Result:** `out/pve-head-2.png` and `out/pve-head-1.png`, preview on top. The credit sits in the same corner at the same size. The zoom, framing and cursor are the same.
- **Mean absolute luma difference:** 4.2/255. It comes from scaling and from the preview's "Running without a compatible GPU" notice, which is page text outside the picture.

## Not covered

- A real GPU, macOS and Windows.
- Seek latency, CPU and GPU load, dropped frames: the app exposes no counter for them.
