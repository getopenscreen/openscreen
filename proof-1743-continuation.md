# OpenScreen #1743 Studio proof continuation

Base `7949d409335c207508ea3abea48cd03183f4a9b3`, head `b79e96c5a0fe35d88a7715a8d57853e231f75ea2`, verified from the live draft and fetched head. This pass produced no new Studio measurements. The [preceding proof](https://github.com/getopenscreen/openscreen/blob/proof/1743-worker-4e23/proof-1743.md) reproduced the capture timeout on base and observed the blue destination before the green click response on head in software X11.

## Build and session checks

- The documented packaging workflow has no run at either commit in the upstream repository. The [head diagnostic run](https://github.com/getopenscreen/openscreen/actions/runs/48291768788) uploaded Windows x64 and macOS arm64/x64 helper bundles. The [head CI run](https://github.com/getopenscreen/openscreen/actions/runs/48291768818) had no listed artifacts. The [base Nix run](https://github.com/getopenscreen/openscreen/actions/runs/47895716683) published only Xvfb diagnostics. These records supplied no verified Studio pair.
- Vivobook was leased and SSH worked. The root filesystem had 265 MiB free and reported 100% use. The inspected rusuban login sessions were remote TTYs. This run lacked the reserved X11 computer-use tools. The machine probe and doctor commands were denied by Rusuban shell rules. No build or app launch was attempted. Wayland, a physical GPU, and hardware capture remain uncovered.
- The Mac was leased and SSH worked. Its data volume had 76 GiB available. The only console login shown was for a different account. No build or app launch was attempted.
- Windows interactive desktop and GPU checks remain pending. The personal desktop was left unused for this unattended run. Both acquired leases were released.

## Resume in Studio

1. Have the owner authorize and provision non-release packaging builds at both exact SHAs on an approved builder. Use the documented packaging workflow on exact-SHA refs in an approved repository context or supply independently verified equivalent builds with matching native payloads. Stage the packages, fixtures and exports on a volume with enough space. Free space on Vivobook or provide a larger authorized Linux test volume.
2. Reserve an isolated X11 desktop with OpenScreen computer-use access and verify that screenshots and input reach Studio. Provision an authorized interactive macOS test login with computer-use and a consented Windows session if those platforms are required. Use an authorized Wayland and hardware GPU session for coverage beyond software X11.
3. Save a light and a heavy reference as valid .openscreen projects in Studio with their media accessible at the same paths on both builds. The tracked tests/fixtures/sample.webm is a light input candidate used by the GIF export test. The exact head's Studio empty state accepts an OS drag-and-drop of a .openscreen project via the built-in project loader. This gives a supported route around the import chooser that stalled previously. Runtime drop and the fixtures still require verification.
4. Open identical reference projects through approved computer-use on each build. Export at identical settings and compare decoded frames for pixel identity. Capture the preview at a fixed instant and compare the export frame at the same instant and preview size for effects, composition and timing. Repeat light and heavy playback, seeks and exports on the same machine and graphics backend. Record export duration, preview FPS and frame time, seek latency, CPU/GPU usage and dropped frames. Evaluate export time and preview FPS against the ±5% tolerance and retain the frame hashes, comparison images and timing data.

Evidence remains pending. The PR was left untouched.
