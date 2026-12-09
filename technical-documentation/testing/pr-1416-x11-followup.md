# PR #1416 follow-up on Vivobook

Partial proof. Live head 767c7beb5c2d249267f3ece96e5be474e6e490c6,
base e0a5f4b0f9fe431ea83f8525f558777e2134a034.

Built both Vite dev versions in separate worktrees and launched their HUDs
in Electron 43.4.1 on the leased 1280 × 720 X11 display. Screenshots saw
both apps and XTEST opened the head's source picker. Used isolated profiles,
disabled HUD content protection, and used Electron's no-sandbox launch
flag after the host's Chromium sandbox failed to initialize.

The session lacked the ScreenCast and RemoteDesktop portal interfaces.
The application-level fallback requires METADATA with zero helper samples
after the one-second grace period. No paired take exercised that path.
The [prior report](https://github.com/getopenscreen/openscreen/blob/8a8d11c74/technical-documentation/testing/pr-1416-vivobook-x11.md)
on the same revisions measured 15.08 s base and 15.09 s head for a
pixel-identical 362-frame short export and checked static first-frame
composition. Its helper supplied cursor samples.

Targeted Vitest passed all 162 tests in 14 files after setting
ELECTRON_OVERRIDE_DIST_PATH to the cached Electron binary.

## Electron sampler harness

Bundled the exact head sampler into an Electron main-process harness on
the same display. Healthy runs used real XInput2 and xdotool queries.
Sent 30 XTEST moves in 12 px steps approximately 85 ms apart, with
six click pairs in the click run. Each phase had a 500 ms lead and tail.

| Phase | Wall | Main-process CPU | Move samples | Button edges |
| --- | ---: | ---: | ---: | ---: |
| Idle | 3.716 s | 50.9 ms (1.37% of a core) | 1 | 0 |
| Moving | 3.850 s | 278.8 ms (7.24%) | 30 | 0 |
| Moving and clicking | 4.146 s | 345.5 ms (8.33%) | 30 | 12 / 12 |
| One injected query rejection | 7.592 s | 209.1 ms (2.75%) | 13 | 2 / 12 |

CPU includes harness input scheduling and excludes watcher and query
children. Base has no equivalent sampler. Healthy presses were stamped
7–8 ms after input dispatch start, press-to-release was 40–43 ms, and
all six click X coordinates matched. Dispatch start includes process
launch and XTEST delivery. This measures harness timing without video
alignment or per-motion latency.

Injected one startup query rejection, then returned Electron screen
positions while retaining the real watcher. Sent clicks at 517, 1,615,
2,710, 3,809, 4,910, and 6,006 ms. Only the last press and release
survived, at 6,014 and 6,056 ms, reproducing five lost clicks.

## Ten unresolved threads

1. The requested-mode gate skips a system take negotiated to METADATA
   even though stop treats it as editable. Zero helper samples leave no track.
2. Async completion order can leave an older button result last. Idle
   hold copies that stale position.
3. A move query still in flight can complete with a newer position at an
   earlier timestamp than a stale hold. Final sorting preserves the jump back.
4. Shared backoff drops both button edges. Reproduced in the harness.
5. A rejected motion query consumes the dirty flag. A motion-aware
   watcher needs another motion event before a periodic retry can run.
6. XI2 matches motion against each raw chunk. A split header loses the
   sole motion signal despite the button parser's buffering.
7. README needs the unambiguous-monitor-geometry qualification.
8. README needs the nonempty-sample condition for writing a sidecar.
9. README should scope 10 Hz to periodic motion queries. Button edges
   add queries.
10. README should qualify METADATA by zero helper samples and the
    requested mode gate.

The ten threads are on [PR #1416](https://github.com/getopenscreen/openscreen/pull/1416).

## Gaps and retry

Repeat the paired capture in an authorized Linux session with ScreenCast
and a reproducible zero-helper-sample METADATA take. A test-only wrapper
that suppresses helper cursor events could separately exercise the path
by fault injection. Measure process-tree CPU, motion and click alignment
against the recorded frames, heavy-project preview FPS, frame time, seek
latency, dropped frames, export time and moving preview/export parity.
Physical Wayland requires an authorized logged-in test compositor and
usable portal. Hardware GPU proof requires an accessible render node
and working graphics stack. The isolated session reported unavailable
GLX/EGL, and its test account lacked render-node access.
