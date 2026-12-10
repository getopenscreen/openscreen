# PR #1728 camera gap QA on vivobook, run 3713

## Scope

Linux x86_64, reserved X11 display :191 at 1280×720, Studio at 1200×720, llvmpipe/CPU fallback. Tested packaged head e417c09a93285c5120c4ae0f268016b58f9439f7. The retained AppImage SHA-256 matched the prior receipt (12eb12475b8b67d6651cc513096b79623a02cb9bc0fcf9644a36e81a11e4a431), and the launcher verified the native addon and app.asar. App interactions used the enrolled Rusuban Desktop QA tools.

Live main was 85da807c4480f4f24148d54d40e5653cfdad67e8 at both checks. The staged comparator from [the prior run](https://github.com/getopenscreen/openscreen/blob/9a7ec4a7/QA-1728-vivobook-fae3.md) used the native addon from historical base 357ccfaabc57d652aae5098ac70c0f22fa0861c6 in the head package. A live-base Linux package was unavailable in the push CI and diagnostic artifacts inspected. The historical comparison has that limitation.

## Studio results

- The Save picker filled the screen from its upper-left corner and clipped its buttons. Pointer double-clicks navigated into the existing writable per-run directory. After launching an extracted Ubuntu twm package only on the reserved X11 display, XTEST Return submitted the picker repeatedly. This isolates a session focus/window-management dependency. Window listing and targeted activation remained unavailable in the adapter.
- The truncated fixture was rejected on head with the camera-specific error for clip 1, matching the prior historical-base result.
- The camera-gap project exported at 1920×1080, 60 fps, 300 frames. The camera sample at (1778,938) was RGB (254,23,0) at 0.5, 1, 1.17, 2 and 3.9 s and (255,255,255) at 4, 4.1 and 4.5 s. The fixture camera has a timestamp gap after source 1.983333 s until 8.000000 s. Clip 2 maps source 5–9 s to timeline 1–5 s. The export held red through the gap and resumed white at the expected point.
- Preview/export agreement failed in the gap. A ruler click just after the cut at approximately 1.17 s, displayed as 1.2 s, showed the green main image and white PiP after settling. The export at that time has the green main image and red PiP. The same white PiP appeared at the displayed 1.0 s after seeking back from 4.1 s. At approximately 4.1 s, preview and the export scaled to 423×238 agreed on the resumed white main image and white PiP. Preview timestamps are approximate because the Studio readout rounds to tenths.
- The ordinary 1080p60 reference matched the staged historical-base export. FFmpeg SHA-256 over decoded video was e63fd9d06afbcfddfe3d9f84607af67fa299275d81507bd5995204d0ef18f4f8 for both.
- The two-stream heavy project completed on head at 1920×1080, 60 fps, 480 frames. The output file's creation-to-last-write interval was 18.09 s for this run. This measures file-writing time only. Balanced live-base timings, preview FPS, frame time, seek-to-paint, CPU, GPU and dropped frames remain unverified.

Overall evidence remains pending. Live-base comparison, performance parity, Wayland, hardware GPU/capture, Windows and macOS remain open.
