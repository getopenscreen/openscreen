# Windows Studio follow-up for PR #1764

Tested head 7d01e304f4475219af1987fc8d7085b565c222af against prior base 85da807c4480f4f24148d54d40e5653cfdad67e8. The live PR head matched before and after the desktop check.

On windows-qa, the desktop driver reported console 1 at 1024 x 768. The session initially showed the base Source 30 fps MP4 export error, hwdevice_ctx_init: -1313558101. The prior comparison records the matching preview initialization failure. The staged head installer SHA-256 matched the prior receipt (AE3198A5C54D5D3EF90B9FD863E837511F6DCBC41AF692E7ADE1D9D1F7358017).

Using the enrolled desktop driver, I launched the staged head through its QA shortcut and opened Studio. The launch receipt identifies 7d01e304 and shows no encoder override. Studio displayed the moving fixture in a padded composition and identified CPU rendering. The loaded take was 31.4 seconds. I clicked the ruler near 10 seconds, then Play. The subsequent screenshot showed active playback at 26.2 seconds with the moving fixture in a different position. This was an interaction smoke check. The seek landing and latency were not independently measured, and the take differed from the base's 22.451-second recording.

The prior head export decoded all 365 frames using the WARP fallback with libopenh264. This run produced no additional export. Shared simple and heavy references, decoded pixel equality, same-instant preview/export composition and timing, export wall time, preview FPS and frame time, seek latency, CPU/GPU utilization, and dropped frames remain pending. The observed base initialization failure prevents a valid base timing or pixel comparison on that take.

The session used the VirtualBox virtual display. Repeat the matched comparison in a separately authorized physical D3D11 session with shared simple and heavy projects and a base initialization preflight.

Prior report: https://github.com/getopenscreen/openscreen/blob/471191db/technical-documentation/testing/windows-1764-comparison.md
