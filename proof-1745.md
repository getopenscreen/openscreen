# PR #1745 verification

Head `2cc6d12e036816e2652d676a16ff0ef664c079a8`. Main base and merge base `7949d409335c207508ea3abea48cd03183f4a9b3`.

## Independent scene comparison

Ran the exact main loader and PR loader with the same current-schema document, plus the 12 existing export project tests. All 13 tests passed. Windows Node 24.14.0, Vitest 4.1.10. The isolated test imported the unchanged main loader source from `git show 7949d409335c:src/cli/exportProject.ts`.

Generated the 1920×1080, 30 fps, two-second H.264 media with:

```sh
ffmpeg -f lavfi -i testsrc2=size=1920x1080:rate=30 -t 2 -c:v libx264 -preset ultrafast -movflags faststart camera.mp4
```

With a rectangular 25% PiP, main produced a 270×203 rectangle at (1628, 855). The PR produced a 270×152 rectangle at (1628, 906). The PR's entire scene matched the base scene built with camera dimensions already supplied, the input state expected after preview metadata backfill. The difference between base and head for the missing case was confined to layout at the scene level (webcam position, rectangle, radius and per-clip layout). With no camera or already-saved camera dimensions, the loader outputs were deeply equal and neither loader probed.

The old loader issued zero camera probes and the PR issued one per load in the missing case. The test read genuine video metadata by running `ffprobe -v error -select_streams v:0 -show_entries stream=width,height,duration -of json camera.mp4` in the injected probe callback. Across 12 runs the median including process startup was 72.9 ms, with a 68.3–91.0 ms range. This measures the independent reader on a small local MP4. Production uses Chromium's HTML video metadata event, so its elapsed time and the cost of sequential probes on a heavy project are unmeasured.

## Desktop evidence

Pending lease outcome. The Mac lease was refused because the server tried to fetch into `worker/1712-proof`, which was checked out in another worktree. Vivobook left its queue without a lease after one minute. Windows requested the owner's desktop approval.

The scene check establishes geometry only. Unmeasured checks include decoded frame hashes for unaffected reference exports, same-instant native preview versus CLI export at preview size, and pixel differences outside the intended PiP correction. No real-app A/B export time, preview FPS, frame time, seek latency, CPU, GPU or dropped-frame data were collected for either normal or heavy workloads. The ±5% gate is unverified.

Raw substitute probe times in milliseconds, in run order:

```text
68.3233 80.1983 72.9198 78.0306 72.8813 77.2869
71.1973 71.7404 70.1334 91.0057 82.1665 72.6387
```
