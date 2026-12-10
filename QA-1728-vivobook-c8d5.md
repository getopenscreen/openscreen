# PR #1728 Vivobook retry

GitHub reported base 2c3b6088aba3d803617678ef905c5553c0d5f4bb and live head ed20135ad94e5aea0c6f1831280201965fa81e72. Neither commit was exercised in Studio.

- SSH reached the leased Vivobook as rusuban. The scoped driver reached the isolated Linux x86_64 software X11 session on display :191 at 1280 × 720, and its root screenshot succeeded. The driver had no window control backend. Its X11 lookup failed to execute wmctrl, and the scoped window list returned no IDs. Studio window activation and an actual interaction remain unverified.
- The Vivobook workspace filesystem had 47 MiB available. The previously documented Nix outputs were absent. Thirteen readable candidate derivation sources matched the base blob for crates/compositor/src/linux_decode.rs and differed from the head blob. One candidate's source was unavailable. This check did not establish exact base provenance for a launcher or recover an exact head launcher.
- WSL staging still reported 877 GiB virtual free space, backed by roughly 30 GB free on Windows C:. Its store contained no OpenScreen 2.4.0 output. Off-guest build space alone does not provide Vivobook runtime storage or fix its driver.

Provide authorized Vivobook staging for both Studio builds (approximately 2.7 GB per Nix closure before deduplication), profiles, fixtures and exports. Verify or build both launchers from the recorded SHAs, including their compositor addons. Provide wmctrl on the scoped driver's PATH and an EWMH-capable window manager in the isolated X11 session. Verify listing, activation, a targeted screenshot and a visible Studio interaction before resuming the proof.

Pending on Linux are base defect reproduction, head camera-frame hold and resume in preview and export, seek recovery, truncated-track handling, unaffected export pixel identity, preview/export agreement and base/head real-app performance including the heavy case. No FPS, frame time, seek latency, CPU/GPU, dropped-frame or export-duration numbers were collected. macOS, Windows, Wayland, physical capture and hardware GPU checks remain pending.
