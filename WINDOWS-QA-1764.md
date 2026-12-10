# Windows QA for OpenScreen PR #1764

Tested head `7d01e304f4475219af1987fc8d7085b565c222af`, from the Windows x64 artifact in [build 48516878337](https://github.com/getopenscreen/openscreen/actions/runs/48516878337). The workflow as a whole was cancelled and the Windows x64 artifact was present.

The enrolled windows-qa Windows 11 guest console was active at 1024 × 768 with VM 3D disabled. The prior run recorded a window, scrubbed in Studio using the CPU renderer and exported at source resolution with no encoder override. This run confirmed the saved file in the export dialog through the desktop driver.

- **Full decode passed.** Copied the existing MP4 from the guest without modifying it. FFmpeg `-xerror` decoded 365 H.264 frames at 702 × 430 and 30 fps plus the AAC stream to a null sink, with exit code 0. Container duration was 12.167 seconds. SHA-256 was `299c94a56d9fc9dba23db9d7133a03a2242a6ef3742428387e7530751b57ef81`.
- **Visual parity at displayed 6.5 seconds passed.** Closed the export dialog and compared the live paused Studio canvas to the 6.5-second export frame scaled to 389 × 238. The fixture, window placement and wallpaper composition matched visually. Studio overlaid its CPU-rendering notice. The fixture view is static at the sampled instant, which limits the timing check.
- **Base comparisons pending.** Base `85da807c4480f4f24148d54d40e5653cfdad67e8` had a diagnostic helper bundle and no packaged Windows build in Actions. The guest had no Node, npm or Cargo on PATH. The unaffected-reference pixel comparison and light/heavy export time, preview frame rate, frame time, seek latency, CPU/GPU usage and drop measurements remain outstanding. Physical D3D11 requires a compatible authorized session.
- **Gates.** CodeRabbit passed. The macOS compositor Rust job was still running in [CI run 48516891581](https://github.com/getopenscreen/openscreen/actions/runs/48516891581) at the last check. Evidence remains todo.
