# OpenScreen #1755 exact-build macOS QA handoff

The enrolled Mac ran macOS 27.0.1 (26A434) on Apple Silicon. The native driver reported screenshot, input, and Accessibility access and enumerated the OpenScreen windows. SSH ran as the leased `rusuban` account. The interactive console was the enrolled `m1` session.

| Build | Commit | Artifact | Verified archive SHA-256 | Staged app CDHash |
| --- | --- | --- | --- | --- |
| Base | `ce663c121ca41be546782f9b4299b10aeffe775d` | [16399554313](https://github.com/getopenscreen/openscreen/actions/runs/48531705147/artifacts/16399554313) | `a39c769528fcc828f2f150a4cef78bf59e7f66430413e9585c22f5e0cb77729a` | `b73fec3e18c863d0d863388b7dbede7c9d86eb3e` |
| Head | `3dfa080063724bb2630dc23462438ae98fd70019` | [16401071177](https://github.com/getopenscreen/openscreen/actions/runs/48531705302/artifacts/16401071177) | `f1256d31ed32fd5615244dfcca827ed7afbbb66729ad7a979e0a742e0f439b07` | `e2b7d1a85d563649c8bb60d4a42d959afbdee19c` |

Both downloaded ZIP hashes matched the GitHub metadata, including the workflow head association. Both pre-staged bundles at `/Users/m1/Applications/OpenScreen-1755-{ce663c12,3dfa0800}-QA/Openscreen.app` passed `codesign --verify --deep --strict`. Both report version 2.4.0, bundle identifier `com.etiennelescot.openscreen` and Developer ID team `M4LK7C6S84`.

## Blocked checks

The exposed desktop launcher is for the installed signed app and has no bundle or profile parameter. The SSH launcher directs exact-build launches to the coordinator-managed console route. I requested fresh launches and separate writable fixture copies in the journal. This lease had no fresh exact-build Studio identities or output paths to record in `active-identity.txt`. The available shared fixture inventory contained cut and control projects. The heavy project was absent from that inventory.

This run produced no new Studio exports or performance samples. The prior signed comparison saw outgoing drift on the base, matching outgoing cut and control frames on the head and 144 matching decoded control frames across the two builds. Its incoming preview screenshot showed source time 2.533 s. The exact export frame at timeline 2.400 s showed source frame 75 stamped 2.500 s, so the preview-size comparison remains pending. [Prior signed Studio report](https://github.com/getopenscreen/openscreen/blob/qa/1755-mac-studio-d0fb/docs/qa/1755-signed-mac/README.md)

After the authorized console launcher stages both bundles with LaunchServices `open -n` and absolute disposable `--user-data-dir` arguments, confirm each Studio window against its fresh PID, executable and profile. Save that mapping and the output paths in `active-identity.txt`. Repeat the cut and unaffected comparisons and run matched normal and heavy workloads for export duration and preview FPS within 5%. Frame time, seek latency, CPU, GPU and dropped frames remain unmeasured.

Overall evidence remains pending. Windows stalled before Studio. Linux X11 showed a black desktop with 22 MiB free. Neither platform was retested in this lease.
