# PR #1728 Windows Studio QA

Status: pending. No Studio runtime check completed on this attempt.

- Target: windows-qa, the enrolled Windows 11 VirtualBox guest with its virtual display. The authorized interactive session, GPU, and live display dimensions could not be verified. No physical capture or hardware GPU coverage.
- GitHub confirmed PR head 8e2f39221edb46b026f6c3ad5eb3c1bdb29c6472 and base 2c3b6088aba3d803617678ef905c5553c0d5f4bb. A separate fetch of the PR ref confirmed the head.
- Rusuban queued the Windows lease. The SSH probe reset during key exchange, and the desktop driver rejected doctor and window listing because this run lacked an active lease. Neither Studio build was launched.
- The exact head and base CI runs retained zero artifacts. Their Windows diagnostic artifacts contain the WGC helper and diagnostic scripts. No exact-commit Studio package was found in the enumerated GitHub runs.
- Generated the documented still-gap and sparse-screen H.264 media and a camera ending at 2 s in the worker staging folder. The fixture media was untested in Studio.

Pending on Windows: base reproduction, camera hold and recovery in preview and export, ordinary seeks, truncation rejection, matched preview/export timing and composition, decoded pixel identity on the unaffected export, and heavy-case export time, preview FPS, frame time, seek latency, CPU/GPU utilization, and dropped frames. No app output or measurements were collected.

Retry requires a verified interactive windows-qa session and runnable builds for the two commits. An older Windows run reached Studio but encountered a D3D/FFmpeg hardware-device initialization error on the virtual guest. Check whether it recurs on this pair before attempting performance measurements.

macOS remains pending. Linux staging remains blocked by low disk and an unverified interactive session. Both review threads remain open.

[PR](https://github.com/getopenscreen/openscreen/pull/1728) · [Head CI](https://github.com/getopenscreen/openscreen/actions/runs/48523901764) · [Base CI](https://github.com/getopenscreen/openscreen/actions/runs/48517795494) · [Prior Windows run](https://github.com/getopenscreen/openscreen/blob/qa/1728-windows-worker-f729/technical-documentation/testing/pr-1728-windows-qa.md)
