# Independent verification of draft #1743

Proof status: incomplete. Tested head 2e20bab2e8a3055e98bd9d119ea288c711c1f346 against live main and merge base 7949d409335c207508ea3abea48cd03183f4a9b3. Read the recovery run worker-20261206173520-d60c and its PR comparison. The PR changes the storyboard capture script and its regressions.

All ten pinned-head tests passed. A separate loopback comparison produced these samples with Windows headless Chrome 158, Node 24.14.0, Playwright Core 1.65.2 and FFmpeg 6.1.1.

| Case | Head / base screenshot FPS | Head / base max screenshot gap (ms) | Head / base click error (ms) |
| --- | ---: | ---: | ---: |
| Normal navigation | 17.6 / 14.6 | 474 / 913 | +283 / −8 |
| Heavy navigation | 9.8 / 8.1 | 1040 / 518 | +41 / +2 |
| Heavy unanswered screenshot | 8.4 / killed | 763 / — | −11 / — |
| Heavy stop with unanswered screenshot | 4.6 / killed | 514 / — | −15 / — |

The normal head sample captured the green click response but skipped the blue destination state after a real 450 ms screenshot timeout. The base sample showed both. The smaller pinned-head navigation regression passed. In the heavy injected timeout case, the head recovered even though detach timed out, recorded blue and the click, and returned a decodable MP4. Its longest completed freeze was 0.733 s at −50 dB. The heavy stop injection was armed after recording the click and hit before the capture ended. The head encoded the result without logging a retry for the pending request. Both injected base cases hit the 12 s process cap. Each row has one sample per revision. Whole-process wall time includes browser launch and FFmpeg encoding, and does not isolate stop latency.

## Review threads

- [Replacement open and early pointer activity](https://github.com/getopenscreen/openscreen/pull/1743#discussion_r4817953596): addressed in code on this head. Replacement acquisition shares the bounded retry handler. The first stored frame gates the 400 ms pre-roll and initial pointer log. Both initial-open and replacement-open regressions passed.
- [Detach timeout](https://github.com/getopenscreen/openscreen/pull/1743#discussion_r4817953599): addressed in code. The cleanup deadline is caught and the failed session is discarded. Both detach regressions passed and the heavy timeout scenario recovered after an observed detach timeout. The two threads remain open on GitHub.

## Missing real-app proof

A permitted windowless runner for the production Electron editor, native compositor and preview instrumentation was unavailable. The repository preview benchmark drives the graphical editor. The export CLI instantiates a hidden Electron BrowserWindow, and exact-head CI diagnostics bundle capture helpers rather than the app. No graphical app or computer use was used.

Reference export pixel identity, same-instant preview/export agreement at preview size, and normal/heavy real-app export time, preview FPS, frame time, seek latency, CPU/GPU usage and dropped frames remain unmeasured. The storyboard screenshot timings cannot establish ±5% real-app parity.

## Reproduction

Run the pinned head tests with Node, Chrome and FFmpeg and point PLAYWRIGHT_FROM to a package.json with Playwright Core 1.65.2 installed. For the comparison, use a fresh scratch directory and extract the two revisions of capture.mjs as head.mjs and base.mjs. Guard the final rmSync of framesDir with if (!process.env.KEEP_FRAMES) to retain the concat timing list. Run run.mjs from scratch. Normal and heavy are 640×360 and 2560×1440. The heavy fixture draws 1,800 animated canvas rectangles per requestAnimationFrame. Click error compares the first decoded green frame at 30 fps with the pointer sidecar timestamp. A killed row hit the wall clock limit regardless of its exit field. Raw observations and the regression transcript are adjacent.
