# PR #1728 exact-head QA continuation

- Candidate: `e417c09a93285c5120c4ae0f268016b58f9439f7`
- Base: `357ccfaabc57d652aae5098ac70c0f22fa0861c6`

Verified both SHAs on the live PR and read the unresolved [seek discussion](https://github.com/getopenscreen/openscreen/pull/1728#discussion_r4810718432). The exact diff retains the rounded Linux target (`round(seconds × fps)`, divided by FPS by the software decoder). At 1.010 s and 60 fps the target is frame 61, approximately 1.0167 s. The decoder preserves the next frame when the gap exceeds 0.5 s, including when draining buffered frames at EOF. These are source observations. The prior measurements cited in the thread used a different pair.

## Platform readiness

- **Windows x64, windows-qa.** Both exact installers are published and unexpired. SSH reached the leased rusuban account and `query user` showed that account active on console session 1. The approved computer-use tool was absent from this worker, so app visibility, input, installation and the test pass were skipped. Run the same pair on the dedicated lease with the tool attached.
- **Packages.** [Candidate run](https://github.com/getopenscreen/openscreen/actions/runs/48437171860) and [base run](https://github.com/getopenscreen/openscreen/actions/runs/48437271045).

## Pending real Electron checks

For each applicable platform, reproduce the sparse-camera cut failure on base, verify frame hold and recovery on the candidate, and verify both reject a genuinely truncated track. Compare the first frame from the 1.010 s ordinary cut at 60 fps, and compare decoded frames from an unaffected reference export. Check same-instant composition, effects and timing at the same preview size, including the camera sizing mismatch reported on the earlier pair. Measure heavy-case export time, preview FPS, frame time, seek latency, CPU/GPU usage and dropped frames with exports idle during preview and fixed canvas geometry. Wayland and hardware/GPU coverage remain pending a compatible authorized session. Evidence stays todo.

## Linux and macOS lease follow-up

- **Linux x86-64, Vivobook.** Both Linux package jobs completed successfully and published `openscreen-linux`. The assigned worktree was writable and shared its only mounted disk-backed workspace with the Nix store. It had 91 MiB free. The runtime and shared-memory filesystems had 1.5 GiB and 573 MiB free respectively and were outside the assigned worktree. The DRM render node was unavailable to the QA account. The process-list probe failed due to shell quoting and reported that display 0 was already active. The enrolled X11 session was not revalidated in this run. Provide an authorized disk-backed worktree with about 5 GiB free, then use an enrolled X11 worker with computer-use attached for software-only coverage. Keep Wayland and hardware/GPU checks pending.
- **macOS, mac.** Both arm64 DMG jobs were waiting and neither artifact was published. SSH reached the leased QA account and the worktree had 63 GiB free, but another account owned the console. No Electron app was launched or controlled. Retry with both DMGs and a ready authorized interactive QA-account session with computer-use.

Windows, Linux and macOS leases were released. No Electron checks ran.
