# Draft #1737 verification attempt

GitHub and Rusuban agreed on draft head `2e56a87897a353d67e26b974b6d18d62fd8ae9cf`. GitHub main and the leased Vivobook checkout were `7949d409335c207508ea3abea48cd03183f4a9b3`. Fetching `refs/pull/1737/head` on Vivobook returned the expected head.

The cached main Nix package aborted on `--help` with both display variables removed and `--ozone-platform=headless`. Electron reported that `chrome-sandbox` in the Nix store requires root ownership and mode 4755. The draft Nix build reached compositor compilation. The lease account had no read/write access to `/dev/dri/renderD128`. The Mac lease could not provision a worktree because the mirror tried to fetch into `worker/1712-proof`, which was checked out elsewhere.

The repository's preview playback benchmark (`scripts/perf-ab/gui-bench.mjs`) needs the editor GUI. The windowless export CLI does not run that preview loop. No graphical app was opened. No independent pixel or aligned-frame comparison, export timing, preview FPS, frame time, seek latency, CPU/GPU utilization or dropped-frame data was obtained. The original 7,634-second source and its memory-pressure conditions were unavailable, and the CLI failed before a synthetic reproduction could run.

The prior worker (`worker-20261205184243-eaef`) reported decoded audio/video and packet timing equality on Windows WARP. Quiet 60 s median export was 7.07 to 7.13 s (+0.9%) and peak commit 229.08 to 203.82 MiB. Heavy 600 s was 80.31 to 74.65 s (−7.0%, outside the literal ±5% band) and 798.39 to 614.59 MiB. Those benchmarks predate the final test and helper visibility changes on the draft. See the [draft description](https://github.com/getopenscreen/openscreen/pull/1737).
