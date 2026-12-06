# Verification of PR #1743

Fail on head 5fe9faec08087e2d09c083bf0a5a4c4953fb8820 against live base and merge base 7949d409335c207508ea3abea48cd03183f4a9b3.

Windows headless Chrome 158.0.8127.107, Node 24.14.0, Playwright Core 1.65.2, FFmpeg 6.1.1. One sample per row. Normal output is 640×360. Heavy output is 2560×1440 with 1,800 animated canvas draws per animation frame. A loopback navigation waits 650 ms for the blue page. A click at CSS (80, 60) makes the background green. Click error is the first green output frame timestamp minus the pointer-sidecar timestamp. The pointer coordinates match the requested normalized fractions. Cursor composition was outside this check.

| Case | Rev | Capture FPS | Median / p95 / max gap ms | Gaps >67 ms | Estimated max held slots | Encoded frames | Click error ms |
| --- | --- | ---: | --- | ---: | ---: | ---: | ---: |
| Normal navigation | base | 24.0 | 14 / 253 / 516 | 9 | 15 | 115 | −3 |
| Normal navigation | head | 34.2 | 14 / 133 / 389 | 7 | 11 | 85 | −2 |
| Heavy navigation | base | 7.1 | 56 / 749 / 1283 | 5 | 38 | 113 | −23 |
| Heavy navigation | head | 13.3 | 53 / 189 / 444 | 6 | 13 | 77 | +1 |
| Normal rejected screenshot | head | 20.1 | 14 / 244 / 796 | 7 | 23 | 92 | −14 |
| Heavy unanswered screenshot | head | 5.9 | 55 / 684 / 3183 | 5 | 95 | 184 | +2342 |
| Normal already-closed detach | head | 17.1 | 14 / 333 / 711 | 8 | 21 | 108 | −14 |

Gaps are screenshot start-time differences recovered from concat durations. Estimated held slots are ceil(max gap × 30 / 1000) minus one. FFmpeg freezedetect at −50 dB measured a 3.2 s freeze (96 output slots) from 1.133 to 4.333 s in the heavy unanswered take. That take skipped the blue state. Heavy head navigation recovered from a real CDP “Not attached to an active page” rejection. Base exited 1 on injected screenshot rejection and was killed by the harness after 25 seconds on an unanswered screenshot. In metrics.jsonl the killed flag takes precedence over the default exit value.

An injected replacement session creation rejection and an unexpected detach rejection both ended capture with exit 1 and no MP4. “Session closed” during detach was tolerated. Code inspection places initial session creation outside the screenshot retry handler. Creation and detach timeouts are fatal. The storyboard can finish before the captured error is rethrown.

The bundled regressions passed five of six cases. Navigation failed its “last frame is blue” assertion again when rerun alone on the uninstrumented pinned head. The assertion did not print the actual color. The previous worker reported six passes.

## Missing project proof

The storyboard MP4s differ in frame counts and timing. Pixel-identical OpenScreen reference export, ±5% real-app export time and preview FPS, and same-instant preview/export agreement at preview size remain unverified. Real-app frame time, seek latency, CPU/GPU usage and dropped frames remain unmeasured for normal and heavy projects. Screenshot cadence is a separate measurement. The installed app had no verified provenance for either revision, exact CI runs exposed no packaged app artifacts at inspection, and the repository GUI harness requires an editor desktop. No permitted windowless real-app preview setup or approved desktop setup was available in this run.

## Reproduction

The raw measurements and test transcripts are adjacent. Run the harness in scratch with playwright-core, Chrome and FFmpeg. Extract each revision's capture.mjs as base.mjs or head.mjs and guard both frames-directory removal calls with if (!process.env.KEEP_FRAMES). That instrumentation preserves the JPEGs and concat list. Videos and JPEGs were generated in ephemeral scratch.

