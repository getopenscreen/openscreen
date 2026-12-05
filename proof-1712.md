# OpenScreen #1712 compositor proof

Exact PR head `5c75afcc34ab15b6dd696c7a353b862159ba45c7`, compared with live base `e0a5f4b0f9fe431ea83f8525f558777e2134a034`. Both release N-API addons were built on the leased Apple M1 running macOS 27.0.1, with the same vendored LGPL FFmpeg 8.1.2 and Rust 1.100.1, and loaded in the installed app's Electron in Node mode over SSH.

- **Export pixels.** All six exports of the synthetic 40-second 1080p60 fixture produce the same decoded video framemd5, with 2,400 frames each. SHA-256 of every framemd5 file is `043c2a718abbb397d721ee97cf4ce9c653d1dad3e7bcdac85ae73d367378ebc3`. The scene uses H.264 test-pattern footage and a separate 720p60 webcam track with PiP, padding, rounding and shadow.
- **Same instant.** At source time 5.016667 s (export frame 301), preview RGBA buffers match byte-for-byte between base and head. Applying the editor's separate preview parameters in the harness, the head's 960×540 preview and resized export show the same framing, PiP placement, rounded corners and source image position. Both arms have RGB SSIM 0.952973 against their corresponding encoded export.
- **Headless performance.** Three runs per arm, order base/head/head/base/base/head. Exports used VideoToolbox H.264. Preview figures count new frames observed by polling native readback for ten seconds.

| Measure | Base | Head |
| --- | ---: | ---: |
| Native export median | 12.000034 s | 12.000085 s |
| Export render time per frame | 5.000 ms | 5.000 ms |
| Observed native preview rate, median | 59.98 fps | 60.08 fps |
| Median native seek to first frame near 5 s | 38.22 ms | 38.08 ms |
| Median process CPU time per preview-plus-export run | 18.85 s | 18.75 s |

The reference project, standardized heavy case, real-app preview and GPU utilization remain unverified. Polling native readback does not measure renderer drops or UI seek latency. The leased SSH account has no GUI session and the mission precluded desktop use. Evidence remains incomplete.

The [Swift capture helper](https://github.com/getopenscreen/openscreen/actions/runs/46970353443/job/145658611335) and [Intel diagnostic bundle](https://github.com/getopenscreen/openscreen/actions/runs/46970353199/job/145658615228) passed their targeted reruns. The live PR reports rebaseable, all checks successful or skipped, CodeRabbit successful and its one review thread resolved. GitHub's review decision still reads `REVIEW_REQUIRED`, while the merge state reads `CLEAN`.
