# Timeline waveform zoom benchmark status

Target [PR #1719](https://github.com/getopenscreen/openscreen/pull/1719), head `04d718a946e541a402db2cd7476fd48e0cb1a0f5`, live base `346888d8f65398adffdea832d88c7295bf568129`. The owner requested this long-recording check on #1719. The broader #1715 is a separate implementation.

## Mac and CI

The leased arm64 Mac accepted SSH. Console ownership was m1 and the rusuban UID 503 had no usable launchd GUI domain (error 125). The run's no-window constraint also precluded an Electron desktop pass. No waveform images, interaction timings, capture or export were collected. The lease was released.

The [exact-head diagnostic run](https://github.com/getopenscreen/openscreen/actions/runs/46961794152) failed overall. Its arm64 job was cancelled with no runner name, zero steps and no job log, consistent with cancellation before execution. The cancellation trigger is unverified. Intel macOS and Windows x64 diagnostic bundles succeeded. The separate [CI run](https://github.com/getopenscreen/openscreen/actions/runs/46961794077) passed its reported checks, including Linux tests, both Mac compositor jobs and the Windows compositor check. Runtime feature coverage remains unverified on all three platforms.

## Waveform detail and benchmark still needed

For one 30-minute clip at 900 px viewport width, source inspection predicts 400 base samples versus 600 at fit and up to 4,000 on the head, assuming sufficient peak blocks. At the existing 50x zoom limit, 36 seconds fill the viewport, with roughly 80 versus 8 waveform samples across it. The head caps whole-clip paths at ten times the base sample count and rebuilds on zoom bucket changes. These are calculated values, with responsiveness and actual pause visibility still unmeasured.

Once a permitted GUI session is available, import the same 30-minute clip with known short pauses on both SHAs. Capture waveform detail at fit and maximum shared zoom, and compare median, p95 and worst input-to-paint latency over repeated wheel sweeps at the same viewport and refresh rate. Include playback and path rewrites across zoom bucket boundaries. Verify capture and export on macOS, Windows and Linux before a merge recommendation.

CodeRabbit skipped the draft. The PR was still draft at the final live check and no review request was sent. After the author marks ready, check the exact head, with at most two requests per head and an hour before the second if the first is skipped.
