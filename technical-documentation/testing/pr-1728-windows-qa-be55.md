# PR #1728 Windows Electron QA

- Candidate `e417c09a93285c5120c4ae0f268016b58f9439f7` ([Windows artifact run](https://github.com/getopenscreen/openscreen/actions/runs/48437171860)).
- Base `357ccfaabc57d652aae5098ac70c0f22fa0861c6` ([Windows artifact run](https://github.com/getopenscreen/openscreen/actions/runs/48437271045)).

Both Windows x64 installers downloaded successfully to temporary worker storage. The leased windows-qa machine accepted SSH as the dedicated rusuban account. Windows reported that account active on console 1. The first desktop doctor reported a 1024 × 768 session with capture and input available while unlocked. Window enumeration and repeated screenshot requests then failed with “The Codex ACP adapter exited (1)” and PowerShell progress output reading “Preparing modules for first use.” A follow-up doctor returned the same error.

The approved desktop tool could not demonstrate visibility or control of the actual app. Neither installer was run. GPU and hardware capabilities were unverified. The camera-gap cut and recovery, unaffected export frame identity, same-instant preview/export agreement and heavy-case performance measurements were skipped. Evidence remains todo.

Linux still needs authorized X11 storage. macOS still needs the two DMGs and a ready authorized GUI session. See the [previous handoff](https://github.com/getopenscreen/openscreen/blob/qa/1728-e417c09-7d06/technical-documentation/testing/pr-1728-qa-continuation.md).
