# Independent verification of draft #1743

Head `db9d0f94cdf3b305d12585d09daca68aea091f94`. Live main and merge base `7949d409335c207508ea3abea48cd03183f4a9b3`.

## Headless capture

Windows, Node 24.14.0, Chrome 158.0.8127.107, Playwright Core 1.65.2, and FFmpeg 6.1.1. The loopback server delays the blue destination by 650 ms. A storyboard click turns its background green. The decoder samples the corner away from the heavy fixture's 1,800 animated canvas draws. Click error is the first green decoded frame timestamp minus the pointer-sidecar timestamp. Each normal take is 640Ã—360. Heavy takes are 2560Ã—1440. No cursor overlay was rendered.

In six paired normal navigation takes, both revisions recorded blue before green. Head click errors were âˆ’20, +8, âˆ’13, âˆ’8, âˆ’11 and +25 ms. Main click errors were +392, +5, +17, +16, +11 and +32 ms. Test and comparison processes overlapped during part of this run, limiting cadence and wall-time comparisons. The comparison script changes only JPEG retention in the exact revision sources. The bundled regression suite uses the unmodified head script.

The heavy unanswered-screenshot take on head recovered after 450 and 900 ms screenshot deadlines and a 100 ms detach timeout. It recorded the blue destination at 2,733 ms and the green response at 2,833 ms for a +7 ms click error. The longest completed freeze was 1.567 s at âˆ’50 dB. Main reached the 25-second harness cutoff. Clean heavy navigation showed both colors on both revisions, with âˆ’4 ms click error on head and +1 ms on main.

All 11 exact-head regressions passed, including repeated unanswered screenshot requests during stop, initial and replacement session errors, detach rejection and timeout, and bounded persistent failure.

The near-stop injection comparison produced decodable normal and heavy MP4s on head with −2 and +7 ms click error. Main hit 25 seconds after confirmed heavy injection. Its normal comparison reached the cutoff before the injection was logged, so that row does not isolate a stop failure. The bundled stop case keeps returning unanswered requests through shutdown.

## Missing production proof

The Mac lease was refused because workspace provisioning tried to fetch into `worker/1712-proof`, which is checked out in another worker's worktree. Vivobook was reported offline and the lease request queued. The owner desktop was excluded by the mission's no-graphical-app rule. Ubuntu WSL exposes GPU device nodes and FFmpeg's CLI, but lacked Xvfb, Electron and a discoverable libavcodec development package at inspection. The repository preview/performance harnesses require a running graphical OpenScreen editor with a native compositor. Exact-head CI exposed diagnostic helper bundles and no packaged editor artifact.

A permitted isolated editor session and exact head/base native compositor builds are needed to measure decoded pixel identity, same-instant preview/export agreement at preview size, and normal/heavy export time, preview FPS, frame time, seek latency, CPU/GPU usage and dropped frames. Headless storyboard metrics measure browser screenshot capture and FFmpeg output.

## Review

The [replacement-open and early-pointer thread](https://github.com/getopenscreen/openscreen/pull/1743#discussion_r4817953596) and [detach-timeout thread](https://github.com/getopenscreen/openscreen/pull/1743#discussion_r4817953599) were both outdated and unresolved. The head bounds session-open failures inside the common retry budget, waits for a successful initial frame before storyboard pre-roll and pointer logging, and retires a failed session after a 100 ms detach deadline even when detach fails.

## Reproduction

In scratch, install playwright-core 1.65.2 and put FFmpeg on PATH. Extract `plugin/skills/openscreen-capture/scripts/capture.mjs` from the two revisions as `head.mjs` and `base.mjs`. Prefix the two `rmSync(framesDir, ...)` calls in each copy with `if (!process.env.KEEP_FRAMES)` to retain the JPEG concat list. Point `CAPTURE_BROWSER_PATH` at Chrome and run `node run.mjs`. To run the bundled tests on the unmodified head, set `PLAYWRIGHT_FROM` to the scratch package.json and run `node --test tests/plugin-capture.test.mjs` from the exact-head checkout. A row with `killed: true` reached the 25-second comparison cutoff even if `exit` displays zero.
