# PR #1728 Studio QA prerequisites

Base: `2c3b6088aba3d803617678ef905c5553c0d5f4bb`.
Head: `ed20135ad94e5aea0c6f1831280201965fa81e72`.

The [previous checkpoint](https://github.com/getopenscreen/openscreen/commit/1a6cf008) reached the isolated Vivobook software X11 desktop. The 98 MiB available there could not hold even one Studio build. X11 window targeting and application smoke remain pending.

## Build availability

- The [base Nix run](https://github.com/getopenscreen/openscreen/actions/runs/48517795614) built `/nix/store/kz8d1fj7zgmkijx149pcgd08b3jrm0c0-openscreen-2.4.0` on its runner. The [PR Nix run](https://github.com/getopenscreen/openscreen/actions/runs/48531754530) built `/nix/store/rzwhwdb48warmbbv869g0lyi1v4pkbw4-openscreen-2.4.0` on its runner. Verify the source checkout before using PR CI output as an exact-head build. Both closures were about 2.7 GB. Each run retained only the 2,913-byte Xvfb diagnostics. The regular CI runs retained zero artifacts.
- The [base diagnostic run](https://github.com/getopenscreen/openscreen/actions/runs/48517795486) supplied macOS x64, macOS arm64 and Windows x64 archives. The [head diagnostic run](https://github.com/getopenscreen/openscreen/actions/runs/48531754444) supplied macOS arm64 and Windows x64 archives. Archive listings show a diagnostic script, documentation and a native capture helper. Neither run supplied a Studio launcher or the compositor addon.
- [Head macOS x64 job](https://github.com/getopenscreen/openscreen/actions/runs/48531754444/job/149102044835), attempt 2, was cancelled with an empty runner name and no steps or job log. There is no observed compile or packaging error. The reason for cancellation is unavailable. The missing Intel diagnostic archive does not block the arm64 Mac route. That route needs exact arm64 Studio launchers and an authorized interactive session for the QA account.
- The authorized off-guest WSL workspace root is `~/rusuban-work`. Its filesystem reported 877 GiB virtual free space, with about 30 GB free on the Windows C: volume. WSL has Node 22 and Nix, but its Nix store exposes only older OpenScreen outputs. The native toolchain probe found no system FFmpeg or PipeWire pkg-config entries. No exact runnable pair was recovered. Downloaded diagnostic archives are in the disposable worker Windows work folder under `base` and `head`.

## Next leased test

Vivobook software X11 is the route that has already returned an isolated desktop screenshot. It needs additional authorized staging for launchers, profiles, fixtures and exports, plus driver window targeting and a real Studio smoke. An authorized Linux builder with sufficient staging can use the repo's Nix build on each exact commit and supply the full runtime closure to a compatible test session. If using a GitHub Actions build for comparison, verify the checked-out SHA and compositor provenance. macOS additionally needs an authorized interactive QA session. Windows QA was previously unreachable and Windows Studio packages remain missing.

Pending on all platforms are camera-gap hold and resume, seek recovery, truncated-track handling, preview/export agreement, unaffected-export pixel identity and heavy-case performance. Wayland, physical capture and hardware GPU remain pending. No desktop was driven in this recovery run.
