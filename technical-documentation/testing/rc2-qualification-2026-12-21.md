# Native RC2 qualification on 21 December 2026

**Partial. Hold the cut.** [Packaging run 50826489975](https://github.com/getopenscreen/openscreen/actions/runs/50826489975)
built revision `7a03dbf94348b3db1b4e2b8953910b38a82cedb7` on
`codex/rc3-native-integration`. These QA packages have no public tag. The native
manifest still reports rc.1 in some surfaces. Match the executable before comparing runs.

| Machine | Installed program | Executable SHA-256 |
| --- | --- | --- |
| Windows QA VM | NSIS, openscreen-win.exe | `e202f8de62a438fa52735f66b93ee6a81c5e61459aa3fd9dda2444a4463286d3` |
| Mac M1 | /Applications/OpenScreen.app, OpenScreenApp | `b2d4f53327dc2fee2fea502f5f9f22e3532138ccd34915edd049ebfc426a9965` |
| Vivo | AppImage, openscreen-linux | `57171eab21407a62edcd58b7e73eb0eb1c9709cc63731e2187243145dedbf123` |

## Desktop evidence

Refract captures are indexed by revision, OS and capture name in the local RC2 QA folder.
The screenshots, project fixtures, audio files, exported media and crash report stay on
the QA controller. No recordings or machine logs are included in Git.

- All three desktops showed the HUD in both orientations, a single Record switch,
  the audio file picker without a voice-over popover, the transcript settings gear,
  text and arrow handles, custom gradients, export progress and the exported file in its folder.
  Inspect `U9-*`, `G1-*`, `G2-*`, `G3-*` and `E1-*` alongside the OS-specific evidence.
- The French and Spanish speech appeared after imports without clicking Transcribe.
  The cold download finalized Whisper small Q8 and Silero. File modification times
  stayed unchanged on the warm import. Model SHA-256 values were
  `49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f` and
  `2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987`.
- Windows and Linux kept an explicit PiP segment while changing the initial vertical
  layout to Camera Only. The Linux export showed a fixed Dual Frame camera and a
  smaller PiP camera during a zoom. Its Edit clip dialog showed the source image.
- The Linux recording switch appended 50.3 seconds to a 10.1-second clip. The desktop
  had no system tray, so the stop operation used the public StatusNotifierItem interface.
  The Mac system picker opened and the HUD returned to the original horizontal anchor.

## Measurements and reproductions

A 440 Hz tone with speech at 44.1 and 48 kHz was played at 1×, 1.5× and 2×.
The installed CLI exported 13.013 seconds per fixture. Hann-window FFTs found 440 Hz
at every speed in all six MP4s. The same test used real desktop playback via the
PulseAudio monitor, BlackHole and WASAPI. Linux and Mac stayed at 440 Hz.
At 1× Windows measured 439.75 and 440 Hz. At both faster speeds the 44.1 kHz
endpoint produced 404.25 Hz for both files. Retest the endpoint change with `8efd20e23`.

- Windows `U1-menu`, `U1-after-click` and `U1-repeat` show an inert AI settings
  menu item. The last row flag describes a separator. Retest `ad8056827`.
- Mac `N4-open` succeeded initially. Close a modified project, choose Discard, then
  use `open -a /Applications/OpenScreen.app edit.openscreen`. `N4-reopen` shows
  a crash. PID 60664 terminated with SIGSEGV in objc_retain underneath
  EditorMainWindowController.show and openProjectURLs. Retest `90ca909e7`.
- On the Vivo the AppImage with a positional MP4 opened an empty editor.
  On `d833ea718`, `N9-positional` and `N9-transcript` show the 9.8-second video and
  its Spanish transcript. The source SHA-256 stayed unchanged.
- The A3 fixture mixes synthesized speech and stationary pink noise at −15 dBFS.
  After alignment with the clean speech by cross-correlation, export SI-SDR improved
  by 6.37 dB on every OS. Estimated stationary SNR improved by 24.26–24.27 dB.
  Estimate the speech power by subtracting pause power from active power. Nonlinear
  suppression makes pause power an imperfect estimate of residual noise during speech.
  The Linux diagnostic build logged 1,600 successful 480-frame stereo hops and no
  errors in export. Preview did not emit a final count on shutdown.

## Mac QA clean install

Use the verified inner ZIP digest from the packaging manifest. Quit OpenScreen first.
Run `bash native/macos/scripts/qa-clean-install.sh "$zip" "$sha256" --check` to validate
the ZIP, signature and bundle ID without replacing the application. Omit `--check`
to back up the previous application and replace the standard installation.
On an authorized QA Mac use `--reset-microphone` for the microphone scenario or
`--reset-tcc` for microphone, camera, screen capture and accessibility. Both options
target com.getopenscreen.OpenScreen only. The script does not reset projects,
preferences or model caches. Use an isolated profile for cold downloads.
The M1 rejected an incorrect ZIP digest, passed the check, then reinstalled the
verified binary and reset its microphone permission.

## Skipped scope

All manual checklist, Transcript V3 and MCP cases not explicitly described above
remain **skipped** on this run. They need a complete pass on the corrected packages.
The desktop QA leases provide X11 on Linux and a virtual Windows guest. Physical device
routing, Bluetooth HFP, Focusrite, Wayland portal, real multi-display behavior and
hardware VA-API need the corresponding equipment or session. Paid generation requires
a configured provider and permission to spend credits. No public updater chain can
be inferred from an unpublished package. The 2.5.0 comparison, historical Electron
coverage, remaining persistence, transcript and recovery paths, and headless companion
suite are outstanding. A green build alone cannot close these checks.
