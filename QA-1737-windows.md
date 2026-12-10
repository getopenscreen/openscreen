# OpenScreen #1737 | Windows Studio QA

Comparison base: `7949d409335c207508ea3abea48cd03183f4a9b3`. Draft head: `c43d9ea991d5b4cb8bc3f4e2f21965ec3b38989b`. The two commits have the stated base as their merge base. [PR](https://github.com/getopenscreen/openscreen/pull/1737)

## Build provenance

- GitHub Actions built the Windows x64 installer after checking out the exact draft head. The artifact is `openscreen-windows-x64`, ID `16347932457`, with archive SHA-256 `439300c0cc07864f98b74b118fe1ee03102d2a7d0be32578c18aea9799f8c34f` in GitHub's metadata. [Build job](https://github.com/getopenscreen/openscreen/actions/runs/48433516148/job/148766127393) · [Artifact](https://github.com/getopenscreen/openscreen/actions/runs/48433516148/artifacts/16347932457)
- No Build Electron App run was found for the exact base. The base's Windows diagnostic artifact contains the WGC helper and diagnostic scripts. A Studio build with the compositor from the exact base still needs to be produced and fingerprinted. [Base diagnostic run](https://github.com/getopenscreen/openscreen/actions/runs/47529972865)

## Checks pending

- Segment-offset and long audio exports, including decoded audio hashes, true peaks, stream and packet A/V timestamps and peak memory.
- Pixel identity of an unaffected export and preview/export parity at the same instant and size.
- Real-app light and heavy measurements for preview frame rate, export elapsed time, frame time, seek latency, CPU/GPU usage and dropped frames.
- Windows Studio, Linux software X11 and macOS remain pending. The prior Vivobook run hit disk space and Electron sandbox blockers. Wayland and hardware GPU coverage still need compatible authorized sessions. [Linux report](https://github.com/getopenscreen/openscreen/blob/2331fd42/QA-1737.md)

The private 1080p60 reporter source remains unavailable. The synthetic 2h07m14s fixture can exercise the duration path separately. [Open issue #1726](https://github.com/getopenscreen/openscreen/issues/1726)

## Windows session

Rusuban granted the dedicated windows-qa lease. SSH authenticated as the rusuban account and quser showed it in active console session 1. Both commits were present in the leased worktree's object database. Node, Cargo and the MSVC compiler were absent from the SSH session's PATH.

No approved computer-use tool was available in this worker, and the shell policy denied the desktop doctor command. The preceding leased worker verified the same active console but the enrolled bridge still timed out after restarting its existing task. The installed 2.4.0.0 application from that check has no verified source commit. This run stopped before launch and released the lease. Neither exact build ran on the guest, and all Windows Studio checks above were skipped. [Bridge diagnosis](https://github.com/getopenscreen/openscreen/commit/dd9d6e4d)

Retry on the dedicated windows-qa guest after its administrator restores the enrolled bridge and an authorized desktop-QA worker verifies screenshot, app input and reconnect. Stage a clean exact-base x64 build using the base's pinned Node/npm, native compositor and FFmpeg build steps. Use the exact-head CI artifact, or produce both builds with the same toolchain for the paired performance measurements. Record executable and compositor fingerprints. Confirm the guest's GPU scope before interpreting the measurements.
