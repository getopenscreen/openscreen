# Windows Studio proof for #1737

The Windows export smoke check is incomplete. The staged session from worker-20261210004747-62cf was for head `c43d9ea991d5b4cb8bc3f4e2f21965ec3b38989b`. The required base is `7949d409335c207508ea3abea48cd03183f4a9b3`.

On windows-qa, the authorized rusuban account was active in console session 1 at 1024 × 768. The desktop driver captured the real Electron Studio window and clicked Export MP4 at source resolution (966 × 558), 30 fps. The inherited export dialog showed a suspended GPU device error (0x887A0005) and a warning that no compatible GPU was available. The retry reached the Save exported video dialog. Desktop input then timed out, followed by a missing-lease error. SSH subsequently timed out during banner exchange. No file was confirmed. GPU performance on physical hardware is outside this guest's verified scope.

The exact base has a Windows diagnostic bundle in run 47529972865. The bundle contains diagnostic helpers. CI run 47529973006 exposes no app artifact. The baseline was checked out separately at the exact commit. The Windows capture helper built and its build-time checks passed. The pinned FFmpeg SDK downloaded and verified on retry. The native compositor build exhausted memory at default parallelism and was retried with CARGO_BUILD_JOBS=2. A complete Studio package was still unavailable at the last desktop check. The local npm install used Node 24.14.0 and npm 11.1.0 and reported the repository pin of Node 22.22.1 and npm 10.9.4.

Pending checks include a completed export on both revisions, peak memory, audio content and timing, unaffected export pixel identity, preview/export agreement at the same instant, and heavy-case export time, preview frame rate, frame time, seek latency, CPU/GPU use and dropped frames. Linux and macOS proof is also pending.

PR #1737 is draft. Head CI jobs passed. CodeRabbit posted a review comment, the check rollup showed no CodeRabbit check, one review thread was unresolved, and GitHub reported the merge state as blocked. Issue #1726 is open.
