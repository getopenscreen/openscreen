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
endpoint produced 404.25 Hz for both files. See the endpoint retests below.

- Windows `U1-menu`, `U1-after-click` and `U1-repeat` show an inert AI settings
  menu item. The last row flag describes a separator. Fixed in `ad8056827`.
- Mac `N4-open` succeeded initially. Close a modified project, choose Discard, then
  use `open -a /Applications/OpenScreen.app edit.openscreen`. `N4-reopen` shows
  a crash. PID 60664 terminated with SIGSEGV in objc_retain underneath
  EditorMainWindowController.show and openProjectURLs. Fixed in `90ca909e7`.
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

## Installed revisions and retests

The [Windows build](https://github.com/getopenscreen/openscreen/actions/runs/50834754783)
at `8efd20e23` and the [three-platform packages](https://github.com/getopenscreen/openscreen/actions/runs/50841903381)
at `cd16e15a4` reopened AI settings from the Windows menu and restored the pitch.
All six Windows preview measurements fell between 439.75 and 440.25 Hz. The Mac
and Linux preview measurements and all 18 exported values were 440 Hz.
The installed tools exported the speed fixtures. The interactive desktop export
tests separately covered custom backgrounds, progress and the completion screen.

On `cd16e15a4` the local neural engine processed stereo audio in 480-frame hops.
The table gives changes in dB relative to bypass for the 16-second speech fixture.
Preview counts are cumulative checkpoints. They can include repeated audio.
Export reported a final count and no processing errors on each platform.

| Desktop | Preview hops | Preview ΔSNR | Preview ΔSI-SDR | Export hops | Export ΔSNR | Export ΔSI-SDR |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Windows VM | ≥1,500 | +27.52 | −3.20 | 1,600 | +24.26 | +6.37 |
| Mac M1 | ≥3,000 | +18.91 | +6.51 | 1,600 | +24.27 | +6.37 |
| Linux Vivo | ≥1,500 | +37.08 | +6.50 | 1,600 | +24.26 | +6.37 |

In the Windows guest the treated speech drifted as much as 160 ms relative to
the global alignment. Half-second windows show an abrupt change around 4 seconds.
The second treated recording ended before the full noise interval and was excluded.
Keep the guest preview open for investigation.

- On the Vivo, the X11 QA session needed the PipeWire runtime directory of the
  audio server. After connecting to it, the recording contained the 661 Hz mic
  signal at −12.05 dBFS and the 997 Hz system control at −131.32 dBFS.
  Remove the temporary routes after the test. The session has no Wayland portal.
- On the M1, `N4-first`, `N4-dirty`, `N4-discard` and `N4-reopen` on `cd16e15a4`
  show the same process reopening a document after Discard. All 18 translation
  catalogs shipped. A recording made with Apple's picker on the original build
  contained the floating HUD and camera, duplicating the separate camera track.
- On the M1, the intermediate `2a43e4150` limited the picker to windows. The
  corrected Release executable built locally at `1ef02710b` used the packaged
  resources from `cd16e15a4`. Its SHA-256 was
  `145b6358c6e402964c51016b6bdbc7328e40f24ee595ad201bcddeb797db382e`.
  Two successive recordings used the system picker without a global grant.
  The HUD and camera stayed above a blank Safari window. All 810 raw video
  frames had minimum luma 234 or 235 in the 1520 × 328 overlay area at (390, 664).
  The microphone track carried 661 Hz at −21.92 dBFS with system audio disabled.
  The next take produced 27 French words automatically. The legacy override
  separately caused the expected screen recording permission request.
- The Windows guest had silently refused to record with less than 500 MiB free.
  After clean installation of [`12e611ecd`](https://github.com/getopenscreen/openscreen/actions/runs/50849093786),
  `Preflight-low` showed the warning at 488 MiB. Removing the verified installer
  restored 611 MiB. The tray stop command appended 29.8 seconds and returned to
  a 47.8-second timeline in `Preflight-stop`.

## Follow-up evidence

The VM and a physical Windows PC ran the same `12e611ecd` executable
(`f947aab8b38ba878ee2269dee8ac21ab76d63a61ffddd8dfa27f85cac7d22da8`).
The portable copy on the PC used an isolated profile. At 44.1 kHz both runs
logged at least 1,500 error-free hops. The VM's two-channel output gave
+27.35 dB ΔSNR and −2.61 dB ΔSI-SDR with local offsets up to 178 ms.
There was drift during bypass too. The eight-channel physical endpoint gave
+27.43 and +6.24 dB respectively with offsets between −0.188 and +2.083 ms.
This comparison does not isolate a cause. Keep the guest result open.

The desktop comparisons below used `12e611ecd` on Windows, `486530a3e` on
the M1 and `cd16e15a4` on the Vivo unless a retest revision is specified.
Later M1 builds used a locally rebuilt Release app with ad hoc signing
and packaged CLI, MCP, frameworks and resources from `cd16e15a4`.

- In `U6-*`, the exported shape matched the roundness setting at 70% on Linux
  and Windows and at 40% on Mac. The synthetic camera was visible in the
  Linux composition, while the separate crop control reported no webcam.
  The Windows export used the authorized physical host. The VM has no camera.
- In `L6-*`, Split separated the clip and its zoom at 8.9924 s on Windows,
  10.3597 s on Mac and 9 s on Linux. The saved files contained contiguous
  zoom fragments anchored to the corresponding clips.
- In `L2-*`, removing the first Dual Frame region preserved the second one.
  The Vivo initially kept an uncovered interval from 2,034 to 6,000 ms.
  After a clean install of [`971241237`](https://github.com/getopenscreen/openscreen/actions/runs/50859213816)
  the preceding PiP reached 6,000 ms, Camera Only continued until 11,985 ms
  and the second Dual Frame retained its ID and interval. Undo and redo
  matched. The running binary and the extracted program both hashed to
  `93fbd8b238f2d22ebc13d903c5ef651c12f5a784060ff42ffd539167ac056058`.
- In `L5-*`, applying automatic zoom twice left five disjoint intervals on
  Windows. A single recorded clip with two manual intervals gained one
  automatic interval at 15,729–17,729 ms on Mac (`bde4da850`) and Linux
  (`971241237`). The repeated action added no duplicates on either desktop.
- In `T4-*`, Overtype and Insert produced “Salut” then “ici” without
  Regenerate in all three exports. The Mac preview originally missed “ici”
  while the parent frame was held. On `bde4da850` the same saved project
  displayed both words at 0.8 and 1.2 s, and the exported frames agreed.
  In `T5-*` toggling the Voice and Camera selections changed the queue.
  The Linux count and row indicators need further checks. No generation ran.
- On the M1, after the OS screen grant and restart on `1ef02710b`, a stored
  completion flag hid the permission review despite a remaining missing grant.
  In `486530a3e`, `M2-review`, `M2-quit-in-review` and `M2-reopened` show the
  panel returning across a normal relaunch. On `0f61b5a90`, after local
  authentication, the system removed PID 88620 and launched 90835 three
  seconds later. The review was already visible on resuming control with
  Accessibility still missing. `M2-validated`, `M2-system-after`,
  `M2-relaunched` and `M2-manual` also show manual reopening.

## Fragmented Windows recordings on the M1

The Windows take used for auto-zoom had a duration of 29.800933 s in ffprobe.
AVFoundation reported zero seconds in isolation. During app preloading it could
return a credible duration without a single decoded frame. `L5-primary` and
`L5-cold-seek` on `bde4da850` showed the prior project or a black canvas.
Repackaging the original streams without re-encoding restored the picture in
`L5-flat`. Checking only for zero duration in `696ac3646` missed the warm path.

On `0f61b5a90`, the installed Release executable had SHA-256
`a1477a4276cd07fdc3fb13403be49c311c2edf306e54e5628cbd2fd6a1e4e314`.
The preview probed a real frame before using a temporary remux for this asset.
`VFR-first`, `VFR-seek`, `VFR-playing` and `VFR-stopped` show the desktop,
the zoom at 17.3 s and playback beyond 20 s. `T4-after-switch` and `VFR-warm`
show the edited captions and a return to the Windows take. After a normal
quit there were zero preview copies. The original SHA-256 stayed
`3ab03bfadd376fc060d9b1a01ffa7d00f0158a4b66b929ebeff4590641eefdc4`.
This is one real Media Foundation recording. The fallback needs temporary
storage and has not been exercised on an hour-long recording.

## Drag and seek observations

Desktop inputs came through Computer Use. Refract captured the ends of the
gestures. Separate local FFV1 recordings captured the intervening frames.
The blue rounded zoom region remained visible during the drag on the Vivo
at 1.689 s and in the Windows VM at 3.450 s in the respective `L4-motion.mkv`.
In `L7-motion.mkv`, media drag feedback appeared before release at 1.383 s
on the Vivo and 2.950 s in the VM. Both timelines gained a clip.

On the Vivo, two synchronized X11 strips recorded the source timecode and
the pointer on the ruler at 100 fps. From the first frame with the pointer
at its destination to the rendered target, five drags took 40, 50, 40, 50
and 40 ms. Five separate clicks gave a 40 ms median too. The VM's second
GDI trace gave 321, 254, 209, 213 and 222 ms for five pointer positions.
The 48 ms median sampling interval missed the button transitions. This is
a performance concern. It cannot establish the exact click-to-frame latency.

## Common camera and annotation checks

The next comparisons used the installed Windows `12e611ecd`, Vivo `971241237`
and M1 `0f61b5a90` applications. All three showed the PiP-only note in
`L3-check`. In 1280 × 720 exports with a turquoise test camera, PiP width
fell from 196 to 149 pixels under zoom. The camera width stayed at 345 px
in Dual Frame, 413 px in Vertical Stack and 1,280 px in Camera Only.

For T6, a local test fixture replaced a single camera passage from 5 s to
10 s within one 18-second clip. The previews switched from turquoise to
pink and back at the passage boundaries. In all three 20 fps MP4 files
the replacement appeared on frames 100 through 199 inclusive. The other
260 frames in each file retained the original. No online provider ran.
The three editors also moved and resized a text box and arrow via their
on-canvas handles. The saved projects exported both at 3 and 8 seconds.
See the per-platform `*-L3`, `*-T6` and `*-G2` directories.

## HUD edges and inspector

The M1 and composited X11 screenshots showed a clean edge on light
backgrounds. Without a compositing manager, Xvfb showed a six-pixel black
margin. The Linux result remains partial. See `U4-lighter` and `U4-white`.
The Vivo inspector checks covered composition, camera, transcript, audio
and scrolling the text controls.

On the Windows VM the packaged HUD left two rows of RGB (159, 159, 159)
over a uniform (242, 242, 242) surface. The local `481109aaa` build used
the Cargo dev profile with debug assertions off and the compositor bridge
enabled. The VM temporarily ran that executable with the installed
`12e611ecd` resources. Both rows measured 242 on all channels after
removing the offset fill. See `U4-contrast`, `U4-fixed` and
`481109aaa/U4-comparison.json`. The original executable was restored and
its SHA-256 verified. Repeat the check on the next installer.

On the M1, `N7-settings` and `N7-escape` show the popover closing. In
`G2-size` and `G2-arrow-scaled`, the Annotation heading has no duplicate
or truncated timecode. In `N3-vertical` and `N3-back`, the orientation
icon shows the destination. The Dock and menu bar share the aperture glyph.

On the Windows VM at 1280 × 720, the installed `12e611ecd` editor kept
the scrollbars clear of controls in the composition, camera, audio,
transcript and annotation panels. The transcript gear opened a single
AI Settings window on Voice & Lip-Sync. Scrolling exposed the entire
Avatar Script Studio button. See `U3-*`, `T7-720` and `T7-720-bottom`.

The original Windows `U5-vertical` and `U5-restored` showed the same
orientation icon. For the retest, the VM ran a separate local `591a69848`
executable alongside the installed resources using the same build settings
as U4. Use the three `U5-720-*` screenshots. The earlier attempts cropped
the desktop during the display mode change. The icon now shows the target
orientation in both directions. The idle tray and taskbar icons match
in `U5-taskbar`. The test copy was removed, the installed program hash
verified and the original 1440 × 900 mode restored.

## Installed MCP servers

The `narration_stdio` driver ran 16 cases per OS, including the normally ignored
English Whisper transcription and insert/export through the packaged servers.
All 16 passed on each platform. Linux and Mac used the `cd16e15a4` tools,
Windows used `12e611ecd`. The Windows and Linux test drivers enabled the
compositor assertions separately at compile time. The servers were unmodified.
Logs, SRT, MP4 and JSON outputs are under `mcp-*` in the evidence directory.
The VFR fixture was synthetic. The original reporter's file, the alternative
Windows 8.3 temporary path and paid providers were skipped. These protocol
results are separate from the desktop checklist.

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
coverage and the remaining persistence, transcript and recovery paths are
outstanding. A green build alone cannot close these checks.
