# Proof for #1621 on head 7897b2a

**Head** 7897b2a8ba080bc62469cb15db6e285fcf6b1b94 (camera shadow presets), against **base** main c2471fd10a5d2c734535f90e629bf400469bd51f, its merge base.

## Verdict: pass on Linux and macOS, Windows not run

**Old projects render exactly as before, and every preset looks the same in preview and export.**

- **Old projects, export:** pixel-identical base against head on both systems. On Linux the MP4 files are byte-identical.
- **Old projects, preview:** byte-identical frames base against head on both systems.
- **Export time:** +0.02 % on Linux, −0.08 % on macOS.
- **Preview frame rate:** +1.0 % on Linux (painted frames), +0.02 % on macOS.
- **Six presets:** preview and export of the same instant show the same shadow, composition and timing.
- **Not run:** Windows (the owner's desktop was not leased). macOS ran through the compositor addon from Node, not inside Electron: no GUI session there.

## The compositor claim

- `git diff bd8bfe92..7897b2a -- crates/ src/native/`, each against its own merge base: **two comment lines differ**, nothing else.
- `480b4b1..bd8bfe92 -- crates/`: one constant renamed (`WEBCAM_SHADOW_SPREAD_FRAC` to `WEBCAM_SHADOW_BLUR_FRAC`, same value) and comments.
- So the compositor My-Denia tested on Windows at 480b4b1 is, on the PR's side, the one proven here.

## Reference projects

`scripts/gen-projects.mjs` is `scripts/perf-ab/gen-projects.mjs` (the repo's benchmark projects). `scripts/variants.mjs` cuts its **heavy** project to 12 s and writes:

| project | camera shadow keys |
|---|---|
| `ref-noshadow` | none: a project from before the presets |
| `ref-legacy03` | `webcamShadowIntensity: 0.3`, the old slider at half strength |
| `preset-<id>` × 6 | `webcamShadowPreset` and its six values, as the pane writes them |

The heavy case: picture-in-picture camera, 3D zoom, background blur 26 %, motion blur, cursor motion blur and click bounce, depth of field, text and arrow annotations, captions, a music bed. 1080p60, 720 frames.

## Linux (vivobook, the real app)

- **Builds:** `nix build .#openscreen` of base and of head.
- **How it ran:** the packaged app. Export through `openscreen export`. Preview in the editor under Xvfb, driven over CDP: the project is dropped on the empty editor, the playhead set by clicking the ruler.
- **Limit:** software Vulkan (lavapipe). The rusuban account cannot reach the GPU on vivobook.

| item | base | head | result |
|---|---|---|---|
| Export `ref-noshadow`, MP4 | sha256 9ec2a666… | sha256 9ec2a666… | **Pass**, byte-identical |
| Export `ref-legacy03`, MP4 | sha256 c19fa9ea… | sha256 c19fa9ea… | **Pass**, byte-identical |
| Export time, median of 4 clean pairs | 74.015 s | 74.030 s | **Pass**, +0.02 % |
| Preview, painted frames over 3 plays of 20 s | 205 | 207 | **Pass**, +1.0 % |
| Preview, median gap between frames | 104.7 ms | 101.0 ms | same |
| Preview, p95 gap | 479 ms | 483 ms | same |
| Preview frames at 2 s and 7 s, both old projects | | identical bytes | **Pass** |

Sources: `linux/cmp.txt`, `linux/cmp-seek.txt`, `linux/export-times.txt`, `linux/gui/*.json`.

## macOS (mac, M1, Metal)

- **Builds:** base and head compositor addons (`npm run build:native:compositor:mac`, LGPL ffmpeg from `fetch:ffmpeg:mac`).
- **How it ran:** the addon from Node (`scripts/mac-run.mjs`). Export is `exportMulti`, with the clips, scene and parameters that `openscreen export` builds, dumped by each tree's own code (`scripts/dump.test.ts`). Preview is the live view the editor's canvas is fed from (`createView`, `setScene`, `presentTime`, `readFrame`), at 960×540.
- **Why not Electron:** Electron hangs over SSH on this Mac. The rusuban account has no GUI session, the same blocker as card #1521.

| item | base | head | result |
|---|---|---|---|
| Export `ref-noshadow`, decoded frames | 720 | 720, all identical | **Pass** |
| Export `ref-legacy03`, decoded frames | 720 | 720, all identical | **Pass** |
| Export time, median of 5 (first round discarded) | 4.461 s | 4.457 s | **Pass**, −0.08 % |
| Preview frame rate, 4 plays of 10 s | 60.08 fps | 60.09 fps | **Pass**, +0.02 % |
| Preview p95 gap | 21.2 ms | 21.7 ms | same |
| Preview frames at 2 s and 7 s, both old projects | | identical bytes | **Pass** |

- The MP4 bytes differ between any two runs, base against base too: only the container differs, every decoded frame is the same.
- The preview is capped at the source's 60 fps on the M1, so its rate shows no cost either way.

Sources: `macos/exports.tsv`, `macos/preview.tsv`.

## The six presets, preview against export

- **Instants:** 2.0 s (no zoom) and 7.0 s (inside the first zoom).
- **Method:** the preview frame as drawn, against the exported MP4 at the same frame, scaled to the preview's size.
- **Grids:** per preset, the export crop then the preview crop, enlarged ×2. Row 1: none, close, soft. Row 2: lifted, floating, ambient.
- **Result on both systems:** each preset draws the same shadow in both. `none` draws none. The camera frame and position match.
- **Soft is the old shadow:** its export is frame-identical to `ref-noshadow` on both systems.
- **The presets differ:** each other preset's export differs from soft on all 720 frames.

| system | SSIM preview vs export, 2 s | 7 s | base `ref-noshadow`, same check |
|---|---|---|---|
| Linux | 0.9429 to 0.9429, all six | 0.9669 to 0.9672 | 0.9429 / 0.9671 |
| macOS | 0.9513 for all six | 0.9734 to 0.9735 | 0.9513 / 0.9735 |

- **The SSIM is the same as base's**, so what keeps it under 1 is not this PR.
- **On macOS, part of the gap is the harness:** the editor sends the cursor size to the view as a live parameter, which `mac-run.mjs` does not. The preview cursor is smaller (`macos/cmp-floating.side-2s.png`).

Images: `linux/presets-camera-seek-2s.png`, `linux/presets-camera-seek-7s.png`, `linux/scmp-floating.side-7s.png`, `macos/presets-camera-2s.png`, `macos/presets-camera-7s.png`.

## Not covered

- **Windows:** no run on this head. The PR's Windows compositor code is the one at 480b4b1, which My-Denia exported frame-identical on Windows for old projects. Missing there: export time, preview frame rate, and the six presets in preview against export.
- **A real GPU on Linux:** lavapipe only.
- **The Electron app on macOS:** the addon ran from Node instead.
- **Export timing on Linux:** the first lease ended mid-run and its worktree went with it. The times are copied from the console into `linux/export-times.txt`.

## Scripts

`scripts/`: `run-exports.sh` and `run-more.sh` (Linux export timing), `linux-all.sh`, `run-gui.sh`, `gui.mjs`, `linux-seek.sh`, `linux-cmp.sh` (Linux real app), `run-mac.sh`, `mac-run.mjs`, `dump.test.ts` (macOS), `cmp-export.sh`, `cmp-preview.sh`, `grid.sh` (comparisons).
