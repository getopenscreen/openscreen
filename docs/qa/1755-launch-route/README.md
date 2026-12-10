# OpenScreen #1755 QA launch routes

Read-only review for base `ce663c121ca41be546782f9b4299b10aeffe775d` and head `3dfa080063724bb2630dc23462438ae98fd70019`. The live PR matched the requested head. Proof remains pending.

## macOS arm64

The previous lease confirmed GUI capture, input and Accessibility on the enrolled `m1` console. Both staged bundles passed Developer ID verification. The inspected launcher inventory exposes only a parameterless launch of the installed app. The SSH launcher refers exact-build launches to a coordinator-managed console operation that the lease did not expose. No authorized worker route was established for selecting either staged bundle and supplying a disposable profile. [Launch capability check](https://github.com/getopenscreen/openscreen/blob/00543eea/docs/qa/1755-mac-launch/README.md) · [Signed build handoff](https://github.com/getopenscreen/openscreen/blob/qa/1755-mac-exact-8a63/docs/qa/1755-mac-exact/README.md)

Expose an approved operation in the leased console, or have the authorized console operator perform the launch. Select the verified base or head bundle by absolute path, allocate a new empty user-data directory and separate output and log paths in authorized scratch, and use LaunchServices. The repository documents the following launch mechanism with diagnostic logging and the legacy picker. The absolute profile argument follows the repository's performance harness.

```sh
open -n -a "$bundle" --env OPENSCREEN_MAC_SOURCE_PICKER=legacy \
  --env OPENSCREEN_DIAGNOSTIC=1 --stdout "$stdout_log" --stderr "$stderr_log" \
  --args "--user-data-dir=$profile"
```

Record the Studio window's owner PID, the resolved running executable and its bundle CDHash, the exact profile argument and observed app-created files under that fresh directory, and the output path. Match the executable and CDHash to the signed handoff before interacting with Studio. Use separate writable cut, control and heavy fixture copies. [Launch recipe](https://github.com/getopenscreen/openscreen/blob/3dfa0800/technical-documentation/testing/manual-e2e-checklist.md#running-the-pass-on-a-ci-built-artifact) · [Profile argument in the harness](https://github.com/getopenscreen/openscreen/blob/3dfa0800/scripts/perf-ab/gui-bench.mjs)

## Linux and Windows retries

- **Vivobook isolated X11:** GitHub currently lists unexpired full Linux artifacts for [base](https://github.com/getopenscreen/openscreen/actions/runs/48531705147/artifacts/16401232518) and [head](https://github.com/getopenscreen/openscreen/actions/runs/48531705302/artifacts/16398734070). The prior black desktop and 22 MiB free require a healthy leased X11 session and enough authorized workspace for both extracted builds, profiles, fixtures and exports. Verify archive provenance, the interactive session and capture/input on the exact app before starting. The software X11 result covers that backend. Wayland, physical capture and hardware GPU checks remain pending.
- **Windows QA guest:** Reacquire the enrolled console after SSH and screenshot service recover. Use the verified x64 full packages for [base](https://github.com/getopenscreen/openscreen/actions/runs/48531705147/artifacts/16399424642) and [head](https://github.com/getopenscreen/openscreen/actions/runs/48531705302/artifacts/16399638962). Stage each under the new lease and use the approved console launcher with a fresh profile, confirming the PID, executable and profile and then screen capture and input in Studio. The prior staging succeeded before screenshot and SSH failed. [Windows staging report](https://github.com/EtienneLescot/openscreen-agent-fork/blob/d148473a/docs/qa/1755-windows-51a8.md) The guest covers its virtual display and graphics backend. Hardware coverage needs a compatible authorized session, including owner consent if using the personal desktop.

This review exercised no desktop. Still pending are capture through Studio export, the base/head cut comparison and same-frame preview/export parity (timeline 2.400 s, source frame 75), decoded control pixel identity, and matched normal and heavy real-app measurements.
