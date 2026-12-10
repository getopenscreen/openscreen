# PR #1755 macOS rendering proof handoff

The proof is pending. The live PR head was checked repeatedly and matched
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
respectively. Both revisions completed Vite builds, arm64 helper builds and Rust
compositor addons against the checksummed LGPL FFmpeg 8.1.2 build.
Both compositor addons passed codesign verification. Packaged Studio
bundles and GUI launch identity remain pending.

The [fixture generator](https://github.com/getopenscreen/openscreen/commit/6c37c9cc5585a55821d20c3482b04d6169d51736)
produced the compact recording and two stored projects. FFprobe decoded
120 H.264 frames at 480 × 270 and 30 fps. The MP4 SHA-256 was
`f4fcd9237d3e87d842ec7aaaff9c9ae94ad137dd7d893ebe48272978b92380cf3`.
The same hash was verified after transfer. Separate base and head profiles were staged under `.qa/profiles` with native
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

## Native compositor results

A direct Node harness used the same exported Metal addon API as the
application for four compact 480 × 270 H.264 exports at 60 fps. It read
the fixture's clip boundaries and passed the default arrow sprite, a
fixed hotspot of (0.1, 0.1), no webcam, cursor smoothing 0.5 and auto-hide
off. Native export logged software decode and zero-copy VideoToolbox
H.264 encoding. The Electron CLI attempt over SSH stalled for two
minutes without producing an export and was terminated.

| Build | Project | Frames | Duration | One native export |
|---|---|---:|---:|---:|
| Base | Cut | 204 | 3.400 s | 1.322 s |
| Base | Control | 144 | 2.400 s | 0.931 s |
| Head | Cut | 204 | 3.400 s | 1.286 s |
| Head | Control | 144 | 2.400 s | 0.933 s |

All 144 video frame hashes matched between the base and head control
exports. The identical FFmpeg framemd5 files had SHA-256
`35ae5fc7a026229a64058b6a9e661a47ac8080b464fcf1375052c171bcc25b97`.
The native render API agreed with the decoded head export on pointer
placement at 2.000, 2.300, 2.383 and 2.400 s. A sprite-on versus
sprite-off luma difference located the pointer near x=235 px before the
cut and x=431 px at the first frame after the cut. In the native renders,
the base cut showed x=431 px already at 2.000 and 2.300 s, while the
control held x=235 px. The head cut matched the head control byte for
byte at those instants and at 2.391667 s. The native renderer sampled at
120 fps bounded the head transition between 2.391667 and 2.400000 s,
within 8.34 ms. Studio timing and preview/export agreement are still
pending. The single compact export samples do not meet the heavy-case
performance requirement.

The two arm64 compositor addon SHA-256 values were
`fc72ee6dca93fb4af5bef4906c6584c420b6a0638929c2ace478942d627c899e`
(base) and
`80345e820dec52c2f18a51be28822096dd0b6ff3ce03f3712f86c321ad0ee9fb`
(head). The Vite main bundle SHA-256 was identical on both builds
(`2c880ae29aad6c22303c46f64f9d66549db3d14a82f08fc8a0a77e435f0de5b4`).
The npm Electron binary was arm64 but its original bundle failed strict
signature validation with missing sealed resources. A verified,
appropriately signed app and a permitted exact-build launcher remain
the prerequisites for GUI QA. Full build trees were confined to the Mac
worker directory and no persistent build share was available to SSH.

The [retained synthetic outputs](qa-pr-1755-macos-artifacts/) include
the four MP4s, decoded frame manifests, the native harness and the
head cut frames immediately before and at the cut. To repeat the
harness, run `node sprite-exports.cjs` then `node fine.cjs` in the
worker directory containing the `base`, `head`, `profiles` and
`exports` directories.
