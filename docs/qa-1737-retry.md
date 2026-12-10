# Studio proof retry for #1737

The live draft head was `c43d9ea991d5b4cb8bc3f4e2f21965ec3b38989b`. The requested comparison base was `7949d409335c207508ea3abea48cd03183f4a9b3`. Neither revision ran in Studio during this retry.

## Vivobook preflight

- SSH and the enrolled Linux x86-64 X11 session were reachable. The isolated desktop ran at 1280 × 720 on display `:191`. Computer-use reported xdotool and captured screenshots. Window targeting was unavailable.
- The staging filesystem reported 100% used with 90 MiB free after provisioning, down from 173 MiB. Inodes were 29% used. Shared memory had 573 MiB free. The [exact-head Linux CI archive](https://github.com/getopenscreen/openscreen/actions/runs/48433516148) was 955,734,548 bytes compressed. No exact-head staging was attempted with that space budget.
- `unshare -Ur true` failed with `write failed /proc/self/uid_map: Operation not permitted`. As a launch control, the existing `os-1701.AppImage` opened its HUD using the checklist's `--no-sandbox` flag and a private profile in this worker's worktree. The desktop tool captured the HUD before the timed process stopped. The control build was unrelated to the comparison. The launch log reported absent GLX, failed EGL initialization and GPU process exits.

## Pending checks

All exact-build measurements are pending. This includes segment-offset and long exports, decoded PCM, true peaks, A/V timestamps, memory, pixel identity of an unaffected export, same-instant preview/export parity, and normal and heavy real-app performance. There are no before/after numbers. Wayland, hardware capture and GPU performance were outside the isolated software session. Windows and macOS remain pending.

Retry with authorized disk-backed space for both exact builds, fixtures, decoded PCM, temporary working data and exports. Use the documented launch flag in the enrolled session if sandbox setup still fails. Use an authorized GPU-capable session for hardware measurements.
