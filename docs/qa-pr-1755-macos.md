# PR #1755 macOS rendering proof handoff

The proof is pending. The live PR head was checked twice and matched
`3dfa080063724bb2630dc23462438ae98fd70019`. The comparison base is
`ce663c121ca41be546782f9b4299b10aeffe775d`.

## Leased Mac

The dedicated lease was for `mac` in worker `worker-20261210000342-1d43`.
The machine reported Apple Silicon (`Macmini9,1`), macOS 27.0.1 (26A434)
and 64 GiB available. SSH ran as `rusuban`. The authorized desktop had
an interactive `m1` console. The desktop bridge listed windows and
reported capture, input and accessibility access. The existing
`OpenScreen QA Legacy` window belonged to a QAWindow executable.
A separate installed OpenScreen process was signed on November 23 and
had no verified relationship to either revision. No app, unrelated window
or screen-recording permission prompt was driven.

The SSH account still could not list `/Users/Shared/RusubanQAArtifacts`.
The desktop bridge exposes a launcher for the fixed, installed OpenScreen
bundle. The next lease needs an approved way to launch exact builds with
their respective `--user-data-dir` paths in the enrolled session. Confirm
permission for native ScreenCaptureKit capture in that session for those
builds before the capture-to-export check.

## Build and fixture preparation

The exact [base CI](https://github.com/getopenscreen/openscreen/actions/runs/48299440076)
and [head CI](https://github.com/getopenscreen/openscreen/actions/runs/48309043582)
runs have zero downloadable artifacts. The [base diagnostics](https://github.com/getopenscreen/openscreen/actions/runs/48299440126)
and [head diagnostics](https://github.com/getopenscreen/openscreen/actions/runs/48309043616)
provide a standalone ScreenCaptureKit helper and CLI, without the Studio
bundle or the compositor addon.

Independent detached source trees were checked out at both SHAs under
`~/rusuban/openscreen/worker-20261210000342-1d43/.qa/{base,head}`.
Node 22.22.1 and the arm64 Rust installer passed their upstream SHA-256
checks. Both npm installs completed. The base arm64 capture and cursor
helpers built and passed `codesign --verify`. Helper hashes were
`e61393cd8c2359a6c1452c585d7d7668319b47bf949724262ffaf99054b5792f`
and `28f04a5381d070b41bb870c4448a7a60fee3319d7c4cbf2846405b6cb6c38367`,
respectively. The pinned LGPL FFmpeg source passed its checksum and
entered compilation. The compositor and complete Studio bundles were
still pending.

The [fixture generator](https://github.com/getopenscreen/openscreen/commit/6c37c9cc5585a55821d20c3482b04d6169d51736)
produced the compact recording and two stored projects. FFprobe decoded
120 H.264 frames at 480 × 270 and 30 fps. The MP4 SHA-256 was
`f4fcd9237d3e87d842ec7aaaff9c9ae94ad137dd7d893ebE48272978b92380cf3`
(case-insensitive). The same hash was verified after transfer. Separate
base and head profiles were staged under `.qa/profiles` with native
absolute media paths and an ACL for the enrolled GUI user. The fixture
was staged readable by that user. The worker directory is temporary.
The CI links and fixture generator remain available for restaging.

For a new isolated build, use the macOS build sequence in CONTRIBUTING.md.
FFmpeg installs to `crates/thirdparty/ffmpeg-n8.1.2-macos64-lgpl-shared`.
The addon script looks for `~/.cargo/bin/cargo`. A worker-local build home
can provide that path and keep installer files, npm caches and temporary
FFmpeg files within the worker directory. Record SHA-256 hashes of each
Studio executable, app.asar and native addon, verify the signatures and
match the desktop PID's executable path to the appropriate bundle before
driving its window.

## Pending checks

- With one verified build running at a time, record with an editable
  cursor, stop into Studio and export MP4. Check second-instance behavior.
- Compare cut and control at timeline 2.000 and 2.300 s. At head, check
  the raw endpoint on the second clip's first frame at timeline 2.400 s
  (source 2.500 s). Apply the requested 15 ms tolerance to the transition.
  A 30 fps frame interval is 33.3 ms. Use a time-resolved observation or
  a supplemental higher-rate measurement for the tolerance claim.
- Run all four base/head × cut/control exports with the same preset.
  Compare decoded frame hashes for the complete control exports.
  Compare the cut instants in preview and export at preview size.
- Record repeated normal and heavy workloads on the same backend.
  Include median export time, preview FPS, frame time, seek latency,
  CPU, GPU and dropped frames. Apply the ±5% gate to export time and
  preview FPS. Confirm the tested display, capture and GPU scope.

There are no macOS Studio measurements from this run. Windows and Linux
remain pending.
