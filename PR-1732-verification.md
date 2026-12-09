# PR #1732 verification

Reviewed head a0ac6fdd2e795159c6e2f0a9497a7f87cebd9f7e against merge base dcc56c7146358910b16f09a2d71a6f06309acbc0.

Linux (vivobook) and macOS (mac) were leased, probed via SSH and released. The Linux seat belonged to etienne and the macOS console to m1. Neither had an interactive desktop for rusuban. The Windows personal desktop requires consent and no lease was requested because computer-use MCP was unavailable in this run.

All real-app checks were skipped on all three platforms, including capture and voiceover, reference export pixels, matched preview/export composition and timing, and heavy export time, preview frame rate, frame time, seek latency, CPU, GPU and dropped frames.

The prior head's reported 6.5% slowdown exceeds the 5% threshold and remains unconfirmed. The earlier mixer change at 4a2d6be9 cleared only flagged source PCM windows before the existing overlay pass. At a0ac6fdd, the mixer also retains all decoded replacement PCM until overlay. Sixty minutes of stereo float PCM at 48 kHz is roughly 1.38 GB of extra retained samples. This is a separate risk introduced after the prior measurement. To isolate the slowdown, repeat interleaved base/head runs on the original fixture, then measure audio mix time and peak RSS on a project with many replacement takes.

Diff whitespace check passed. The Intel macOS Rust job failed during dependency setup after DNS and crates.io index download errors. Linux and arm64 macOS Rust checks, Windows Rust check, build, lint, both typechecks, unit tests and CodeRabbit passed in CI.

- [PR #1732](https://github.com/getopenscreen/openscreen/pull/1732)
- [Open PCM retention thread](https://github.com/getopenscreen/openscreen/pull/1732#discussion_r4810973637)
- [Intel macOS job](https://github.com/getopenscreen/openscreen/actions/runs/47518774796/job/145670919297)
