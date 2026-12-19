# OpenScreen 3.0.0-rc.1 on the Vivo

**Partial. No release clearance.** On 18 December 2026 the native Linux build ran on the
Vivo, including capture, GTK editing, local speech recognition, real MP4 export and the
headless MCP suite. The working builds below exposed regressions. A check on an earlier
binary does not certify the final download. The [frozen Linux package](#release-branch-at-79b926b6)
used `79b926b654b38b2d0efad0e6740ecafb003d6302`. The cumulative Transcript
matrix contains eight passes, 21 partial checks and three skipped checks.

## Environment and build identity

- ASUS Vivobook Go E1404FA, AMD Ryzen 5 7520U, Radeon 610M, Ubuntu 24.04.4 LTS x86_64,
  kernel 7.0.0-44-generic. Rust 1.97.1, GTK 4.14.5 and libadwaita 1.5.0.
- The leased Computer Use desktop was an isolated X11 session at 1280 × 720.
  The GTK renderer used Cairo. The native export log identified Vulkan llvmpipe and
  software OpenH264 in that session. The separate CLI/MCP run on the same laptop
  reported the AMD Vulkan adapter, DMA-BUF and hardware h264_vaapi.
- The host GNOME session used Wayland. The test driver had no control of its consent
  dialogs, physical webcam or microphone. A PulseAudio monitor in the isolated account
  supplied known synthetic speech. No personal recordings were uploaded. No provider
  generation was requested.
- The reference was the official 2.5.0 Debian package with SHA-256
  `49bbf564131bb534ed18126849f0eba0ab823e68c07b595de59bf6d941a1954c`.
  It ran in a disposable profile with GPU acceleration disabled. Extracting a deb as an
  ordinary user does not install its privileged Chromium helper. The isolated copy
  used the installed Chrome sandbox helper. The desktop installation stayed untouched.
- The first frozen native source was `aaa66cfdc0228f4b0b1fdd1dc6d404eb7a3dd8a7`.
  The build used a Git archive, a pinned FFmpeg SDK, the verified Whisper helper and
  ONNX Runtime. The package script produced a relocatable x86_64 tarball. AppStream
  and desktop validation passed. The CLI and editor both printed 3.0.0-rc.1.

| Frozen integration artifact | SHA-256 |
| --- | --- |
| Linux tarball | `dbbd68f0ac0e76b6db177e93b002c219ceacf0f169b4860aab0b64a049fb00a3` |
| openscreen-linux | `85cd0a783bcd02d89282c91950b160927afdb6457cfc90a9554af97c43704b08` |
| openscreen-cli | `b5c0e7675bc48337962273239afcea0f87e2d492dd6a54510cdbb554de4ccf1d` |
| openscreen-mcp | `11a304d485c4491429c96f498cdd9c2ec96fac3192ac820358dfd9b59ee11249` |
| openscreen-pipewire-helper | `ef6cf81381bb2e31cab3b383f4e5942c1e59967c1df0291ccbd50c749bc98133` |

## Reproduction and evidence

1. Build with `bash native/linux/scripts/package-linux-native.sh` after staging the
   dependencies from the [Linux workflow](../../.github/workflows/native-linux.yml).
   Launch the extracted `usr/bin/openscreen-linux` outside the checkout. Use a
   disposable profile and `OPENSCREEN_DISABLE_CONTENT_PROTECTION=1` for screenshots.
2. On the [reference desktop checklist](manual-e2e-checklist.md) record the X11 display
   with the 2.5.0 HUD. In Edit press T near 2.2 s, drag the right edge to a 1.5 s
   trim, undo, redo and save. Retain the MP4, cursor sidecar and a copy of the project.
   Open the copy with `--project` in GTK. Compare the preview, trim and exported frames.
3. For [TR3](transcript-v3.md) use a 480 × 270, 30 fps test pattern with an embedded
   source clock. A contains two phrases and a synthetic camera track over 10 s.
   B has speech without camera over 4 s. C has 10 s of silence. D is an occurrence
   of A sharing its asset. E is silent with a camera over 4 s. The initial duration
   is 38.0 s. The synthetic camera tests visibility and timing, not face quality.
   The words have known anchors. Create H from the editor, never by editing a hold path.
4. Save with Ctrl+S and inspect the saved copy for clip IDs, word anchors, speech
   flags, trims, mutes and narration track ownership. Decode exports with ffprobe and
   FFmpeg. Compare frame numbers, the embedded clock, subtitles, camera and silence.
   Use `silencedetect=n=-42dB:d=0.5` on audio. Check the log for missing assets even
   when the export dialog says complete.
5. The local evidence set `os-v3-linux-qa-1797549138223` contains timestamped PNGs,
   actions in `events.ndjson`, isolated project copies, logs and decoded frames.
   Prefixes `baseline25d`, `pkg20`, `gtk24`, `rc25`, `gtk26` and `gtk28`
   identify consecutive passes. These are local evidence labels, independent of
   release numbering.

## Regression log

| Reproduction | Observation and recheck |
| --- | --- |
| Move a slider and press Ctrl+S | An overlapping RefCell borrow panicked after writing. A retest persisted the value and the editor stayed open. |
| Record a display without a Wayland portal | Missing X11 source and missing software H.264 support initially blocked capture. Giving the helper the monitor geometry and staging the pinned SDK produced a 12.700 s take with a cursor sidecar, pause and resume. |
| Preview a later clip and play a kept take | Preview could show another occurrence or a placeholder. Source selection now follows each visible segment. A measured 1.326 s audible interval matched 1.327 s in the test take. |
| Type into a pause 19 s down the document | The viewport jumped back near 6 s. Updating only changed characters kept the caret on screen when the same input was repeated. |
| Reopen after the original hold cache disappeared | The old destination failed a path check. After relocation and rebuild, the saved path stayed inside the new profile and the 0.800 s hold displayed the source clock at 1.400 s. |
| At EOF seek a 4 s, 30 fps clip | FFmpeg at 3.967 s returned zero bytes. At 3.966 s the 16 × 16 BGRA probe yielded 1,024 bytes. The adjusted preview displayed frame 119 on Ctrl+End and again after extending E. |
| Cut the middle letters of “This” and restore | The display rejoined the word while the segment and insertion metadata said “T hi s”. The new fragment ancestry preserved “This” in both fields on replay. Deleting H inside “one” initially left “o ne”. The GTK 29 replay restored “one” in the saved document. |
| Reopen the 2.5.0 project and export at 1080p30 | GTK preview used the expected wallpaper. On the integration tarball the MP4 and GIF lacked the image, despite a successful export dialog. The log reported missing `/wallpapers/wallpaper11.jpg`. The package held the file at `usr/share/openscreen/public/wallpapers`. The shared resolver needed this root. |
| Open Record at 1280 × 720 in French | The CTA was clipped. The revised scrollable settings and translated button fit. Microphone and auto-zoom choices carried through to the HUD. |
| Erase A at 1.000–2.200 s and export, retaining D | GTK 29 saved the narration mute. The decoded MP4 still measured −13.80 dBFS RMS there, exactly the level in intact D. The next phrase measured −16.93 dBFS. |

## Transcript V3 results

These rows describe the passes above, including development builds used to diagnose
issues. Partial means at least one requested variant remains open. The final package
must be judged by its own reruns.

| Check | Result | Observed outcome or remaining gap |
| --- | --- | --- |
| TR3-01 | Pass | A, D and H stayed in the same editable pane with the ordinary preview and timeline. |
| TR3-02 | Partial | Word and pause seeks, C at 19 s, clip changes, collapsed trim times and the 38.0 s end anchor were checked. The combined speed and trim case, including an end cut, exposed a transport duration error. See the final runs below. |
| TR3-03 | Pass | Arrows, selection, Shift, Ctrl+Home/End, Ctrl+Space and undo/redo worked. Entered café through the GTK Unicode input method, copied it and pasted it into the next word. A later run dragged and extended a selection across a soft wrap, replaced it and verified both Undo and Redo. |
| TR3-04 | Partial | The menu floated over text, selection and silence. No interval steppers appeared on silence. The view tooltip showed both shortcuts. The two individual button hover tips could not be verified using scroll events. |
| TR3-05 | Partial | French and English launches, equal top tabs, moving the vertical divider and widening the transcript, plus scrolling to the last row, were checked. At 125% GTK font scaling the French labels and final row were visible at 1280 × 720. The compositor extension needed to force a narrower outer window was unavailable. |
| TR3-06 | Partial | Changed one to un. D retained one, the source timing and camera. Voice on saved retake. Off restored user text with keepVoice. The letter, duplicate and exported caption check is below. No provider job was submitted. |
| TR3-07 | Partial | Inserting hi to inside one yielded one 0.800 s H and two source slices. Insertion at zero and the exact end worked. Deleting H restored the split word in the GTK 29 replay. See the VFR fixture and microphone rechecks below. |
| TR3-08 | Pass | In C at 19 s, Overtype wrote hi to over 5–7 s of C. Switching mode preserved 38.0 s until the next keystroke. A new inserted letter created a 0.400 s hold. Insert also worked over an empty pause. |
| TR3-09 | Partial | A contextual Overtype override replaced letters in one while preserving the original duration. The desktop driver lacked a dedicated Insert key. |
| TR3-10 | Pass | Seven words over a one-second gap exposed Extend. Generate was blocked. Extend added only 1.8 s. Undo restored 38.0 s. |
| TR3-11 | Partial | A selection across duplicated takes replaced the range once and kept both 5.05 s clips. Undo/redo worked. Caption timing at that join and stopping at a cut remain. |
| TR3-12 | Partial | Backspace shortened text without shortening H. Deleting all of hi to left a 0.800 s mute and no trim. Held key repeat and every Delete variant remain. |
| TR3-13 | Partial | The margin restored the original wording after replacement, including an accented edit. No false original marker was offered on an empty typed H. See the restored 0.850 s passage after reopening and resizing below. |
| TR3-14 | Partial | Repeated Ctrl+Backspace, Ctrl+Delete and a cross-clip selection produced real trims. Restoring from the gutter removed both linked trims and restored the duration. See the intra-word regression above. |
| TR3-15 | Pass | Cutting selected dots collapsed 2.2–5.2 s. Backspace at a pause end cut 6.2–6.5 s. Restoring that cut left the neighbouring 6.5–6.9 s voice erasure intact until its own marker was clicked. |
| TR3-16 | Pass | Both trim edges moved on H without switching panels. The margin restored the cut. Deleting H in the timeline removed the clip. Undo brought H back. |
| TR3-17 | Partial | Dragged a cut through three occurrences, reordered and duplicated one, then resized only the duplicate. Duplicating a kept take made a separate clip-bound audio track. Restoring the second copy left the first untouched. The new duplicate speech test preserved 22 references on the target and zero on D. The moving drag preview remains unverified. |
| TR3-18 | Partial | Ctrl+M in C, stop, local words, review, Keep voice, playback and undo worked with synthetic Pulse input. No narration pill. The meter reacted to the virtual source. Boundary and cancellation tests are below. No separate audition control was available in the GTK review dialog. |
| TR3-19 | Partial | Insertion held the frame during capture. Text only inserted a 5.05 s hold with no track. Keep voice made one clip-bound track. No live lip-sync was run. |
| TR3-20 | Pass | Escape cancelled capture and recognition separately. No late text or attachment appeared. A new take succeeded. A 33.05 s dictation then retained the three repeated passages in order and the terminal sentence once. |
| TR3-21 | Partial | Unavailable input and silence caused visible feedback. A retry recognized “This is a new recording.” after stop with local Whisper. The test used a virtual source. |
| TR3-22 | Partial | New speech was violet, corrections retained their original sound, camera requests used separate flags and captions could be switched independently. Unchecked combinations remain. |
| TR3-23 | Pass | Filling a mixed project preserved existing camera passages. Repeating fill reported that all passages already had camera or a pending request. On the text-only fixture, bulk voice and camera requested one and three while keeping an explicit exception on two. The contextual controls restored previously excluded passages. On the next package, repeating fill on fully excluded text explained the exclusions in English and French. The blank project and fully populated project gave distinct guidance. |
| TR3-24 | Partial | No provider key opened Voice & Lip-Sync settings. With no camera the error was visible and recording disabled. French showed a French text and 10 s prompt. Physical capture remains. |
| TR3-25 | Partial | Camera alone on B preserved its ASR words and set cameraRequested. Generate opened missing-key settings. No configured reference or provider was used to reach confirmation. |
| TR3-26 | Skipped | Live generation and navigation require approved spend and configured provider access. |
| TR3-27 | Skipped | Live cancellation and provider recovery require the same access. |
| TR3-28 | Skipped | Changes during live generation require the same access. |
| TR3-29 | Partial | Headless tests exercised local cached media. No complete GUI cache invalidation matrix or pre-rendered avatar project was available. |
| TR3-30 | Partial | Stdio exercised targeted camera restore on a duplicate. Visual comparison of completed generated layers and long loops remains. |
| TR3-31 | Partial | Reopened the edited fixture and a 2.5.0 recording, checked lengths, cut markers, captions and camera. Playback and export of an imported WAV are covered below. Rendered avatar restoration remains. |
| TR3-32 | Partial | A native development export contained 1,155 frames at 30 fps, 38.500 s of video and AAC. Decoded samples showed un, hi on a hold, resumed speech and PiP, the kept take, and untouched D. No generated camera removal was available. |


## Other desktop checklist sections

| Area | Result and coverage |
| --- | --- |
| Launch, HUD, recording | Partial. The isolated X11 HUD accepted settings, capture, pause, resume, stop and opening the editor. The recordings were non-black with a changing picture. Microphone and auto-zoom switches persisted from Record mode. Automatic zoom placement, global hotkey, tray focus, multiple monitors and the minimum disk-space warning need a separate run. |
| Source and peripherals | Partial. The X11 package identified the monitor without an in-app source chooser. The isolated session reported the missing camera and disabled recording one. It offered the virtual microphone. No physical camera modes, gain, latency, microphone switching, background, or long recording checks. |
| Editor and preview | Partial. Media, Edit, Record and Transcript opened. The viewer followed the selected clip, inserted stills, and PiP across transitions. Play, pause, scrub and Ctrl+Space ran. The audio comparison used the isolated Pulse monitor. No high-resolution stress run, A/V sync under load or accessibility pass. |
| Timeline and modifiers | Partial. Trim resizing, seeking, multi-clip cuts, moving and duplicating clips, undo and redo were exercised on real projects. No full zoom, speed, annotation, modifier-under-trim, cursor, click-sound or long horizontal-navigation matrix. |
| Imported audio | Partial. A WAV imported as music. Moving it preserved its duration. The decoded MP4 contained the sound at its new position. No volume envelope or overlapping effects matrix. |
| Transcription, captions and speech | Partial. See the 32 rows above. Local speech ran with Whisper small q8_0 and a known English phrase. No full names dictionary, multi-language speech, caption placement matrix, or provider synthesis. The V3 specification supersedes the older voice-over pill, insertion wizard and Avatar Studio flows. |
| AI and chat-driven edits | Skipped. No live provider credentials or spend approval in this run. |
| MCP | Partial. Stdio tests covered real subprocesses, sessions, narration edits, local cached media, generated-camera restoration, saving, migration, relinking a missing hold, import, subtitle formats, local speech and rendered exports. The test did not connect an external AI chat client or invoke a paid endpoint. |
| Compositor and export | Partial. MP4 and GIF exported, progress completed and decoded frames were inspected. The 2.5.0 source was 7.283 s. Its 1.5 s trim yielded 5.833 s of video at 1080p30. The 720p GIF ran for 5.83 s with 62 stored frames. The wallpaper and original audio failures were corrected and replayed below. No entire export-preset, cancel, speed-audio or disk-full matrix. |
| Settings and shell | Partial. Launches used English and French. The editor tabs, save shortcut, Record screen, divider adjustments and transcript scrolling were exercised. Some secondary labels remained English in French. No complete locale, menu, About, theme, shortcut customization, window-bounds persistence or keyboard accessibility pass. |
| Persistence | Partial. Reloaded a saved v9 fixture including an inserted hold. A copied 2.5.0 project kept the trim. Changing it to 2 s and restoring from the margin left the original file intact. Project deletion, Trash fallback, moving a recordings library and destructive dialogs were skipped to protect the working machine. |
| Linux desktop | Partial. X11 above. Notes reopened with the saved text. Teleprompter scrolling and keep-above were not observed. The isolated MCP session could not interact with GNOME Wayland's portal dialogs. The user console was open. The XWayland capture probe returned BadMatch and the Wayland driver reported missing window targeting. No desktop extensions or permissions were changed. Screen, single-window dimensions, two successive source changes, cancellation before countdown, shared-memory fallback and Wayland CLI recording are unverified. |
| Packaging and updates | Partial. The native package is a standalone tarball. AppImage, Flatpak, zsync, automatic updates, in-place upgrade and stable publishing do not apply to this package. The 2.5.0 project comparison above exercised migration only. |
| Windows and macOS | Outside the scope of this machine report. See the per-platform entries in the release log. |

### Evidence on the Vivo

- Desktop proof set `os-v3-linux-qa-1797549138223`, including `baseline25d`, `tr3-31-v18`,
  `tr3-32-v18`, `gtk29` and `gtk29-muted.log`. Files stay local.
- The 2.5.0 recording SHA-256 was
  `3a44905afadb6707bf4986c7065f7dfb803b7a3215cffec2270ff47d2c0f9186`.
  The copied project SHA-256 was
  `c3095386b7be0e6ce6d166484ccb015abcbf8aa849a66fb6118c6a124d300436`.
- The GTK development executable used for the 38.500 s export was
  `a1b5267a050caa97fc9b198649c936a1895dd7a551d4f60e2467fad4a0c66e77`.
  The rendered file SHA-256 was
  `3bf8406b0e4cc2f4d6468b1ffb2439c66aacee8d5e3df5f3405c293ce80ab566`.
- The first frozen source passed all ten available stdio scenarios at that point,
  including the local Whisper test. Its debug MCP SHA-256 was
  `b458648c25ef0a410f48e16fe63be0bb4017056454525ad48cd71f3c888a294b`.
  The 4.4 s, 110-frame export SHA-256 was
  `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa`.
- The development executable used for the final fragment recheck and mute failure was
  `0681fcd071f9ceff809165c08fe24fa84eaec910b9383fdd2105ae55e6b9773f`.
  The fixture `tr3-muted.openscreen` had SHA-256
  `22adbcc8658e5fa893f66c36ae5c7621c94983b6d6980273655f1d84495eaddf`.
  The export SHA-256 was `c663a69cd1efebc0d526c148b00df5ff53636e782619ae735d0b48dbad86a1c4`.
  Compare RMS in mono 48 kHz float PCM at 1.050–2.150 s, 6.500–7.700 s and
  25.050–26.150 s. The expected sequence is silence, speech, speech.

## Release branch at c790f2d9

The branch initially pointed to `c790f2d96c4e70b4d9fc63f3c8e58e19f15e8e53`.
A fresh Git archive of the relevant sources was packaged on the Vivo. The tarball
was copied to the isolated account, hashed again and extracted as `qa30`.
Both launchers reported version 3.0.0-rc.1.

| Artifact | SHA-256 |
| --- | --- |
| Linux tarball | `3a30e452e72f456690b61eaaac23fbe7bf399077d31dbc56f6ac5fe7ee417381` |
| openscreen-linux | `e0f6216d856db7d515813186691d47cb25933f9c5a71c70162746f9a5e678968` |
| openscreen-cli | `8dba02a2db1154f766b31fcd192ce9d3701bc920048d9637a7f271bdd531e707` |
| openscreen-mcp | `07528e2ca881502f59df9578c00a9aab476a059143e088914005f845a9e99688` |
| openscreen-pipewire-helper | `712930a8bbe041e2e6bc05fbe890e0de4d08aef80b4c4865356193a5c6c84dad` |
| ffmpeg | `37f056123fabcfcfe68ceeb1c1e998a9edab25f611e9b798189ac23de6776214` |

- AppStream and GTK Clippy passed. GTK tests passed 34/34. The local crates emitted
  existing compiler warnings, including binding warnings in the compositor.
  `proof-30.tgz` contains the logs and MCP output.
- With `OPENSCREEN_MCP_BIN_DIR` pointing at the package and its FFmpeg and Whisper
  executables, `narration_stdio` passed 12/12 in 18.42 s with `--include-ignored`.
  This included an ephemeral avatar reference and an end hold on VFR footage with
  a longer audio tail. The 4.4 s hardware export matched the earlier MP4 byte for
  byte. No cloud requests were made.
- A 2.5.0 project re-export now showed the expected wallpaper, framing, cursor and
  zoom. Decoding the 1080p30 MP4 and 720p GIF and opening them in FFplay succeeded.
  MP4 SHA-256 `1ac1df0f733e3ac007fd7d40a0032eebfde32c9f3ca37856113dca6c52f4831f`,
  175 frames at 5.833 s. GIF SHA-256
  `df718db0bf270dc3ef5d4fdfbd7c078856f239b7d14c8152dc83d478ac3fca3c`,
  83 stored frames at 5.83 s. See `rc30-wallpaper` and `rc30-wallpaper-gif`.
- **Audio failed again on this package.** The export of `tr3-muted.openscreen`
  matched the earlier file byte for byte, including audible speech in the erased
  interval. The test dates from before the mixer fix.
- TR3-06 and TR3-13. Reopened the mute, widened the panel, restored from the margin
  and saved. No stale mute or erased words remained. Changed “one” to “un” with
  captions enabled. A showed “un two three” and D still showed “one two three”.
  The isolated monitor measured 0.850 s of speech and a −4.6 dB peak both before
  and after correction. Voice on changed the word to `retake`. Turning it off
  restored `keepVoice` on A alone.
- TR3-07. Clicking the far end of the last dotted line wrongly selected Insert at
  38.0 s. The left edge selected Overtype at 37.0 s. Ctrl+End selected Insert at
  38.0 s. A Ctrl+M take there created a 5.05 s hold, bound its audio at
  38,000–43,050 ms and retained the last frame of E at 3.967 s. The French locale
  transcribed the English fixture as “C’est un nouveau record.” This cross-language
  take checks timing and ownership only.

## Release branch at aba007c3

A clean archive of `aba007c303b129588fba22be8dfc4ff4feb64571` was built and
re-extracted as `qa33`. The package and checksum from this pass are retained
under `linux-pass6/before-microphone-fix` for comparison only.

| Artifact | SHA-256 |
| --- | --- |
| Linux tarball, 134,374,088 bytes | `c68a2d68551a929e6870537a783970fdd37c7a77a86a4540aa5170224d325e7f` |
| openscreen-linux | `a9b9a1fb3f093e6ac6fd6efa22787bcfaa816273488e26c8f2e3d152a305a05a` |
| openscreen-cli | `41f4a87ca0cfee941ef4a95c7de559ad36694a95ac282f99cd5ca6df89668a29` |
| openscreen-mcp | `bb24e410dae7d40a9fd3155e675105f83d5e9c25b82d4e3673a59897024e9f9e` |
| openscreen-pipewire-helper | `5da9f2a6d4efea8d4869e6473c1e50874584893730087a6284bbd88b483cb253` |

- A fresh mouse selection of “one two three” in A and Backspace left a narration
  mute covering 1.000–2.200 s in the saved project. A newly exported MP4 decoded
  to zero samples in 1.050–2.150 s. The next phrase and the same words on duplicate D
  measured −16.93 and −13.80 dBFS RMS, unchanged. Saved project SHA-256
  `b7dfe361fa0c32132c11d592bd4b1190073618bb37bb21a5b10036c5548e1505`,
  MP4 SHA-256 `0e45f83a26887279d5f572f3f898edb104ee2a81231202f710ebc4cd79b57ca4`.
- The compositor unit test for an erased duplicate and a retained replacement passed.
  The stdio test binary built from this archive ran 13/13 in 16.72 s against the
  packaged CLI, MCP, FFmpeg and Whisper helper, including the read-only policy case.
  The headless MP4 still matched the 4.4 s file above. A shared debug target
  initially mixed two Cargo workspaces on a subsequent rebuild. The run used
  the test binary built successfully by `cargo test --no-run` before that conflict.
- Clicking the middle of the last dotted interval selected Overtype and sought to
  37.0 s. The recorder continued after the 38.0 s endpoint. Its timer read 4.2 s
  for a one-second gap when the operator cancelled. This is a failed TR3-18 boundary
  check on this package. See `rc33-last-mic-overrun`.

### Microphone correction before the next package

- A development build tested a recording started inside C at 18.000 s, with 6 s left.
  FFmpeg's time-only limit recorded 6.001875 s and incorrectly created a second
  attachment on D. The revised code takes the available interval from the shared
  `recording_limit`, limits the 16 kHz PCM by sample count and drives the paused
  preview from recorded samples. The original playback gain is never changed.
- With development GTK SHA-256
  `67baa18ca2bd3f6a3512639ce7effbb5029e15af2084e03c196db3a2af9bae10`,
  37 GTK tests passed and the isolated microphone repeated the boundary case.
  The 96,000-sample take ended automatically at 24.000 s. Whisper produced
  “This is a new recording.” before the modal decision. Keeping it persisted one
  18,000–24,000 ms attachment to C. D retained its original asset. Playback contained
  1.326 s of speech and Undo removed the take.
- On a selection covering speech in A the paused preview moved silently during
  capture. The monitor recorded 5.044 s of silence. Escape returned to 1.000 s.
  Play then reproduced the original speech at −4.6 dB peak. No mute or attachment
  remained in the saved file. Evidence labels are `rc35-auto` and `rc35-cancel`.

## Release branch at bd3387a0

The Linux archive from `bd3387a019fe7ccac1c4ae9ba5cb2fd2f5f9fbeb`
was unpacked as `qa36`. The transferred files in `linux-pass7` matched the Vivo's
checksums. Evidence includes `proof-36.tgz`, `qa-logs-rc36-mute-fresh.tgz`,
`rc36-muted.log`, `rc36-wallpaper.jpg` and screenshots prefixed `rc36-`.

| Artifact | SHA-256 |
| --- | --- |
| Linux tarball, 134,381,308 bytes | `27c78eaf972cffbedce83f3bc400602b3bbba7f07d5a8eb4cf33ba61569d1dd5` |
| openscreen-linux | `05026c634bbc9c80c401ac9ffbb40aa16cd226ba221c1a47a044b8b8751f0c08` |
| openscreen-cli | `87406e5ea82606d914fb6fa13900787b25dc559d023f5198b2e472e493d659d4` |
| openscreen-mcp | `04157319aa7413121b0cb715205d4cd3ace57c82bef156e42767c7b4cedb7061` |
| openscreen-pipewire-helper | `f0ec0888e713ec7e00dd0024d9cad1edfb5b5c929c60621af3fdb1c227b9d483` |
| MCP MP4 | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` |

- X11 entire-screen capture with the packaged helper reached the editor with
  10.3 seconds of footage and saved. The HUD appeared on this test recording.
- Fresh selection of three words in A, Backspace, save and export yielded MP4
  `0e45f83a26887279d5f572f3f898edb104ee2a81231202f710ebc4cd79b57ca4`.
  Decoded audio from 1.05–2.15 s was silent. Another phrase in A measured
  −16.93 dBFS RMS. The matching passage in duplicate D measured −13.80 dBFS.
  Clicking the left marker removed the mute and erased-word history. Playback
  peaked at −4.6 dBFS.
- Ctrl+M in silence at 18 s, synthetic Pulse input, automatic stop and Keep voice
  saved a single `narration` track in C at 18–24 s. Playback peaked at −7.2 dBFS.
  Undo restored the silence. The saved take fixture hashed to
  `e100aa430e3937cb2bcff6e077fd2770e8c9f8a91027eea712733b9e1ad6c823`.
- Clicking D while A was transcribing completed with 22 words on A and zero
  on D. The 2.5.0 project reopened with its zoom and cut. Its new 1920×1080
  30 fps MP4 lasted 5.833 s, showed the wallpaper and zoom, and hashed to
  `1ac1df0f733e3ac007fd7d40a0032eebfde32c9f3ca37856113dca6c52f4831f`.
- Clippy succeeded, 37 Linux tests passed, the compositor erase test passed,
  and 13/13 stdio cases passed using the packaged binaries in 16.28 s.
- On this build the Audio, Speed, Focus, Auto-zoom and Layout tools accepted
  clicks without performing actions. The old detached voiceover panel was still
  visible. A new small-source regression test also exposed an aspect error.

### Linux controls and export corrections following bd3387a0

- The development GUI imported a WAV as `music` at the playhead. A 1.5× speed
  edit spanning A/B saved one range and two asset-linked entries. A layout
  change persisted in separate regions. The audio and layout strips were
  visible simultaneously. M, S and C reached the corresponding tools. Auto-focus
  reported the missing zoom, then updated zoom focus. Auto-zoom explained the
  lack of click clusters. The Audio inspector no longer offered a voiceover
  synthesizer. New voices are edited from Transcript.
- On development binary `198d5a1467124606ea9bfc9abcf22eedddf89194b95b17483134b21c30a779e6`,
  moving the WAV pill shifted its start to 1.561 s. Source export of a silent
  320×180 fixture preserved 320×180 at 30 fps for exactly 6 s. FFmpeg detected
  sound only at 2.285–3.617 s inside the moved 1.561–3.821 s track. File hash
  `416304bd89641aae83ff4b0cc50f3c07b8e2fd7859a854371995e25f12969eb8`.
- Caption translation has no confirmation flow for an external LLM in this
  Linux preview. The inactive controls were replaced with a notice. No service
  request was sent. Clippy and 41 Linux tests passed on the updated sources.

## Release branch at 5a2519b5

A fresh archive of `5a2519b5e8695bf75e12a889e3fc1c45ade9ce75`
was unpacked as `qa38`. The transferred tarball and hashes in `linux-pass8`
matched the Vivo. Linux tests passed 41/41, Clippy passed, and the stdio
harness passed 13/13 in 17.72 s with the packaged binaries. The separate
compositor erase test also passed. Logs and synthesized evidence are in
`proof-38.tgz` and screenshots prefixed `rc38-`.

| Artifact | SHA-256 |
| --- | --- |
| Linux tarball, 134,425,731 bytes | `508e37f7843430cc2fd768061f7cac6998d9062330b805003edaa841c2199df5` |
| openscreen-linux | `c26927b200b5d3d4cf97854a4411b17b050768c2342b6ea88d80ed43c0902fab` |
| openscreen-cli | `adbab1336d864e8faa543883c5095cc427361f0b1a3237e6388f210d2f943eaa` |
| openscreen-mcp | `e788ab4f46f03f9959dbee8b90a4315c1114ba0c10e00e4831f713f4dec01f20` |
| openscreen-pipewire-helper | `02c565a43010ea06f67cabea1f027f47c86b3b773a4c9b8252875016278f4c48` |

- A one-letter drag over the “o” in “one”, Shift+O and save reproduced
  separate “O” and “ne” tokens before the fix. On this package A saved one
  “One” token at 1.0–1.4 s and D retained “one”. The 38 s H.264/AAC export
  hashed to `863bdf7a61fe0ef8b1ef930b28ddc36fba938a131278879349264fbc55403497`.
  Frame 39 showed “One two three” and frame 759 showed “one two three”.
  Compare `rc38-letter.png`.
- On the 320×180 clip without an audio stream the older build prompted
  for a key. This one prompted for a voice sample or a model with a preset
  voice, and opened Voice & Lip-Sync. Bulk Voice and Camera respected a
  previous exclusion of “two”. No generation was submitted.
- Starting from A–E, add 1.5 s at 1.5×, then cut 1.5 s upstream. Ctrl+End
  and typing “final” added H with 0.4 s. Five Backspaces preserved the
  full hold as silence. Ctrl+End and two Ctrl+Backspaces cut H and the
  preceding 1.0 s of E. Both trims persisted in `gtk37c-eof.openscreen`.
  The final visible transcript interval started at 34.0 s and playback
  stopped at 35.0 s. The displayed total incorrectly stayed at 36.4 s.
  Export of the control fixture had 1,050 frames at 30 fps (35.0 s).
  Opening the same fixture in build `0703018f6754ca5ad2925f68662cc47a3cb643ed118c7a11fe7c4b555a627509`
  with the shared transport calculation displayed 35.0 / 35.0 s.
- The fresh mute reproduced a bit-identical MP4 to the bd3387a0 run. Restored
  speech peaked at −4.6 dBFS. The microphone take stayed inside 18–24 s on C,
  peaked at −7.2 dBFS and was undone. Transcribing A while selecting D completed
  with 22 words on A and zero on D.
- Repeating the WAV import and move on the package yielded the same 320×180
  export hash as the development binary. At 125% GTK font scale the French
  record button and transcript footer were readable. A 41-item media library
  scrolled to its last item. Searching for “Footage 32” returned just that card.
  **Failed** dragging “Footage 41” to the media workspace strip left one clip
  in the saved timeline. The strip invited a drop but did not accept one.

## Release branch at b052770b

The 18 December run used a new Git archive of
`b052770bfdcc4a49ba415304f709db7807a96375` and extracted its distributable
on the X11 QA desktop as `qa40`. Windows verified the transferred files under
`linux-pass9` against the Vivo's checksums. The CLI and GUI identified themselves
as 3.0.0-rc.1. No publishing or updater step ran.

| Artifact | SHA-256 |
| --- | --- |
| Linux tarball, 134,423,182 bytes | `cebed1a5f537d9b30382085e386be64c890e30be9c962c5de8ebc4a3aa3d7d47` |
| openscreen-linux | `dbb1163949b6c84469e3c54e30494f9a0ae75b2d979b938228fd87860b50538b` |
| openscreen-cli | `5ffa66567df78bfd6b3437f4121530d1157313d78f24044a87e9d9b7eb41afa6` |
| openscreen-mcp | `9a8d4f858d8ade3196379e47238990495d6fc79379129bb13e0a5d88ec5583ab` |
| openscreen-pipewire-helper | `1839cc8fa0d61782e3c7ce54b632eb223018c87571e4f89c5a892ccb25c6167a` |
| MCP MP4 | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` |
| GTK duplicated clip captions MP4 | `863bdf7a61fe0ef8b1ef930b28ddc36fba938a131278879349264fbc55403497` |

- **Automated**. AppStream and package validation, Clippy, 42 Linux tests and
  the dedicated compositor erase test passed. The 13 stdio tests passed in
  17.83 s with the packaged CLI/MCP, FFmpeg and Whisper helper, including
  320×180 and 180×320 export. Logs are in `proof-40.tgz`.
- **Typing and captions**. A new drag selection of “o” and Shift+O kept a
  single token timed 1.0–1.4 s. The duplicate retained the original. The
  38.000 s, 1,140-frame video in `linux-evidence9` is fully synthetic.
  Frame 39 reads “One two three” and frame 759 reads “one two three”.
- **Time and cuts**. Replayed the complete six-clip end-cut case. The seek
  into C at 19 s raw displayed 17.0 s after the upstream speed and cut.
  E's last pause accepted Overtype and Ctrl+End inserted H after its full
  duration. Five Backspaces kept the 0.4 s hold as silence. Two consecutive
  Ctrl+Backspaces collapsed H and the preceding second. The last visible row
  started at 34.0 s. The transport read 35.0 / 35.0 and the decoded MP4
  contained 1,050 frames at 30 fps and 35.000 s of AAC. Its hash was
  `29cf390509a292c94caf9cc59031a413c41d1ea70dc31f9b49608dd7123b58f6`.
- **Sound and isolation**. A fresh Backspace selection on A yielded the same
  mute export hash as bd3387a0. Audio was silent inside A's 1.05–2.15 s range.
  The corresponding duplicate phrase retained −13.80 dBFS RMS. The marker
  restored speech at −4.6 dBFS peak. Ctrl+M stopped at the end of C and
  saved a single 18–24 s narration take. The synthetic phrase played at
  −7.2 dBFS peak. Undo removed it. A separate local Whisper run placed 22
  words in A and zero in D despite changing clip during recognition.
- **Capture, migration and music**. The X11 HUD recorded 7.883 s at
  1280×720 and brought up the editor with automatic zooms. The 2.5.0
  fixture exported 175 frames at 1920×1080 with the default wallpaper.
  Adding the WAV bed and moving it in the timeline preserved 320×180
  resolution and produced 180 frames with six seconds of AAC. Its MP4 hash
  was `416304bd89641aae83ff4b0cc50f3c07b8e2fd7859a854371995e25f12969eb8`.
- **Media library failure reproduced**. Scrolling to item 41 worked, but
  dragging it to the strip followed by Save still left only clip C in
  the saved document. The 2.5.0 reference is `handleDropAsset` in
  `src/components/ai-edition/NewEditorShell.tsx`. A video adds a full
  occurrence at the end. An existing music track is reused.

### Check of the library correction after b052770b

The GTK development executable
`8b5505f8940af97ce5c6fb55264c2e5ff9437a5cdd8ce0dbfdb45dab78763cd3`
accepted a drag of item 41 into the strip. Saving yielded C followed by
lib41, each 6.0 s. Dragging the new clip to the front preserved its ID.
Undo restored the order and another Undo removed the copy. Dropping A
near the start of the trimmed project appended A at 38.4–48.4 raw seconds.
Its six word references, AAC mono source at 48 kHz and camera were present.
The three existing cuts remained scoped to their original clips. Reopening
showed 45.0 s of programme time, up from 35.0. Linux checks passed 44/44,
including MP4 imports with and without an audio stream and a double drop
of one audio asset. Clippy passed for the Linux crate.

## Release branch at 0eb4370a

Built from `0eb4370a2c0a3ec1d7979d35353c460dcd18af78` and extracted as
`qa42`. The transferred tarball and hashes are in `linux-pass10`.
The command logs and synthetic exports are in `linux-evidence10`.

| Artifact | SHA-256 |
| --- | --- |
| Linux tarball, 134,428,363 bytes | `c0ea2dba46962a824780b336749ef3ae3c714b907b0b07544b011e485f4cb519` |
| openscreen-linux | `6407d86008cd22e3bd045f4971179a7b9b0af3d3b135b73e356afbb36c062f35` |
| openscreen-cli | `3a1423b1a8042808096cb8a44b8ac720579155fe458a3a46f09ec7aeb3785305` |
| openscreen-mcp | `27816fd05145eb9449037608d05bd3f41a23aa0fb929c009220c22a8af77e1b6` |
| openscreen-pipewire-helper | `84dde8e53d35023b02f719c66a187cae9210e89ac69463f71510573748d3ea7c` |
| Six 16× CLI/MCP exports | `e6a76384374d52814b67e53f93e441e03d1fa425bce1750ad73252838e87a2df` |
| GTK 16× MP4 | `d92ef8f3f5e550ddb6dde60a034479dc8002644e6daf06538aac5b29bd37eadf` |

- AppStream and package validation, Clippy, 44 Linux tests, compositor erase
  and all 13 packaged stdio cases passed. The stdio run took 18.18 s.
- A 2.5.0 project contains an 18 s movie with a 16× region from 1 to 17 s.
  At b052770b the migrated document showed 8× and exported 4 s from GTK,
  CLI and MCP. Here the GTK pill reads 16× and the player reads 3.0 s.
  GTK, CLI and MCP exported 72 frames at 24 fps and 320×180. The probe
  counted 24 blue, 12 red, 12 green and 24 yellow frames. The decoded
  audio contained the four expected frequencies at 330, 440, 550 and
  660 Hz. CLI and MCP also passed on canonical-only and legacy-only inputs.
  The probe, input and reports are in `speed42.tgz`.
- Editing one letter and exporting captions, two consecutive end cuts,
  and erasing a fresh three-word selection yielded the same MP4 hashes as
  b052770b. Restoring the selection recovered the original sound with a
  −4.6 dBFS peak. Export progress still used the pre-speed frame count.
- Ctrl+M at 18 s recorded only to 24 s, showed the words before review,
  and kept the voice at −7.2 dBFS peak. Undo removed it. A local
  transcription while navigating to D left all 22 new words on A.
  The HUD recorded 6.317 s at 1280×720. The 2.5.0 and WAV-bed exports
  matched the b052770b hashes. Dropping that same WAV card again preserved
  the single music track at 1.561–3.821 s.
- The package passed the library test from item 41 through reorder and
  both Undos. It appended A's complete source at 38.4 s raw after the
  terminal cuts, with six word references, AAC and camera preserved.
  Reopening showed the words of the new occurrence and a 45.0 s programme.
- **Progress failure**. At 1920×1080 and 60 fps the 16× test produced
  180 frames. A sequence of 452-pixel-wide desktop screenshots measured
  4, 23 and 52 green pixels out of 322 before completion jumped to 322.
  The calculated denominator still used 18 s of source time.
- **TR3-20 long take**. Inserting in A held the playhead at 1.533 s. The
  isolated Pulse input played a synthetic sentence group three times
  followed by a unique ending. Local Whisper displayed the text after
  stopping the microphone. Choosing Text only added one 33.05 s hold
  with 71 references in the expected order, three occurrences of the group,
  and exactly one final “This is a new recording.” No audio track was attached.

## Release branch at 43624a26

**Partial. Hold promotion.** The source was
`43624a262c84ea53df31960fc2587079fddc111b` from `release/v3.0.0`.
The QA user ran the extracted bundle as `qa43` on X11. The source archive
was generated from that commit with the Linux build inputs only. Its SHA-256
was `789749a12d5bb57a6bc845b2e2a715a0f4b2030e9158aadf82ed3e5d58826b17`.
The CLI and editor reported 3.0.0-rc.1. The files on the Windows host
in `linux-pass11` matched both the Linux build and the QA copy. A copy
under Downloads on the Vivo passed the full packaged hash manifest.

| Artifact | SHA-256 |
| --- | --- |
| Linux tarball, 134,432,334 bytes | `b7e7b37d2fbcb6c865de18726e3a83d7d74bbbd682aa50d4d523a3e5f5bff5df` |
| openscreen-linux | `277a4c5c951a91ec766150f9fbe1fe952eb8cc69c9a3ae2b6173c1df058816b9` |
| openscreen-cli | `603859e5bab28f0616ce908ebc2b200a63bd51f211e217b5e54da767aab9feb9` |
| openscreen-mcp | `df35359f1b00201b490b4cefe1df43fb56b19b401bcd70dccbffd9dad2803574` |
| openscreen-pipewire-helper | `16a24c238d6f07dd1e9d1c5379bb1ca5546834e844cdd6c26c51e1f07500a9a0` |
| GTK 1080p60 progress MP4 | `5a955adc8214c30941f5f7b166bd0fca3ff544c6e1f7a73b9d26f82376de63fe` |
| GTK duplicate captions MP4 | `863bdf7a61fe0ef8b1ef930b28ddc36fba938a131278879349264fbc55403497` |
| MCP narration MP4 | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` |
| MCP Whisper SRT | `427b7b5c4ee05ca88703fdd3fa53ae6ac6a8bc928382e1241815a826651116e4` |

### Rechecks on the extracted bundle

- **Build and headless checks**. AppStream validation, Linux Clippy, 44
  Linux checks, two core export tests and the compositor erase test passed.
  All 13 stdio scenarios ran with the packaged binaries in 17.57 s.
  Six CLI and MCP exports of the 16× reference passed again. GTK also
  exported the same sequence of 24, 12, 12 and 24 coloured frames at
  320×180 with the same four audio tones as the previous build.
- **Progress**. With the migrated 2.5.0 movie open, select Export, 1080p
  and 60 fps. Sixteen desktop snapshots of the same bar measured its
  fill against the same 322-pixel width. Distinct readings were 16, 23,
  65, 103, 151, 193, 235, 280, 318 and 322 pixels. The percentage moved
  through 20, 47, 73 and 99 before reaching 100. The GTK dialog begins at
  a fixed 5%. An initial backward step observed on the previous build
  did not occur in this run. The file contained 180 H.264 frames and
  3 s of AAC and matched the previous export byte for byte.
- **Transcript and captions**. Replacing the first letter of “one” on A
  yielded one timed word from 1.0 to 1.4 s. The first caption read
  “One two three” and the duplicate read “one two three”. The exported
  1,140 frames at 30 fps retained that distinction.
- **Cuts and microphone**. The compounded speed and trim seek showed 17.0 s
  at 19 s raw. Inserting “final” at Ctrl+End left a 0.4 s hold after five
  plain Backspaces. Two successive Ctrl+Backspaces removed the hold and
  the prior second from the programme. The last visible row started at
  34.0 s. The player stopped at 35.0 / 35.0 and the decoded file had
  1,050 frames at 30 fps. Erasing a fresh three-word selection muted A
  between 1.05 and 2.15 s at the measurement floor of −160 dBFS. D retained
  −13.8 dBFS RMS. The margin restored A and its speech at −4.6 dBFS peak.
  On C the automatic recording stop kept the take within 18–24 s. The
  text appeared before review. Keeping the take and playing it produced
  −7.2 dBFS peak. Undo removed it. A concurrent change of selection during
  local recognition left 22 words on A and zero on D.
- **Capture**. From the X11 HUD, record the monitor with audio off,
  make two clicks, stop and save. The recording contained 8.467 s of
  1280×720 H.264 at 60 fps. The saved project had a system-owned recording
  clip, one auto-zoom and no audio stream. The isolated test desktop
  included the recording controls.
- **Migration, media and undo**. The 2.5.0 project rendered 175 frames at
  1920×1080 with the correct default wallpaper. Importing and moving the
  WAV preserved 320×180 for the short fixture. Dropping its music card
  again left one music track at 1.561–3.821 s. Scrolling to item 41,
  dropping it on the strip, dragging the new clip to the front and invoking
  Undo twice produced the same four saved orders as the development check.
  On the trimmed project a third occurrence of A kept six word references
  and its AAC and camera sources. The three prior trims were still scoped
  to A, E and the hold. After reopening, the added occurrence occupied
  38.4–48.4 s raw. Its text was visible and the player showed 45.0 s.
- **Media choices and French scaling**. At 125% GTK font scale the three
  top tabs and the French start-recording button fitted. With a text-only
  project, bulk voice and camera preserved the exception on “two”. The
  contextual controls then re-included that word independently for each
  medium. Generate opened the French Voice & Lip-Sync settings without
  a key, with the localized reading text, an unavailable-camera warning
  and a disabled 10 s recording button. No generation ran.
- **Residual wording issue on TR3-23**. On a new A–E project with a 1 s H
  at the end, bulk camera requested B. Deselecting B in context and
  repeating bulk camera preserved all three excluded words. The status
  incorrectly stated that every passage already had a camera or a queued
  generation. Re-enabling B in context restored all three requests.
  The six snapshots in `bulk-43.tgz` show the correct saved state.
- **Additional release cases**. Overtype of just the middle letter in
  “two” rendered “One too three”, with the caret between the two o's.
  The second word remained timed 1.4–1.8 s. After reopening, D still
  displayed “one two three”. With six explicit references on A and D,
  dragging in A again and saving and reopening left six references in
  source order on each of the three occurrences. Capitalizing the newly
  appended occurrence changed its asset only. A second run with a tail
  cut from 8 to 10 s on A preserved that cut only on A.
- Cutting two seconds from the 4 s final E, then cutting all of E, moved
  both clock values from 38 to 36 and 34 s. The export held 1,020 frames
  and 34.0 s of AAC. Reopening and clicking the marker restored all four
  seconds, 1,140 frames and 38.0 s of AAC. On the speed fixture the
  terminal marker restored H and the end of E together, moving the clock
  from 35.0 to 36.4 s. The restored export agreed at 1,092 frames.

## Release branch at aedae1fa

**Partial. Hold promotion.** The source is
`aedae1fa309a1628f9233fe8e8a49449a4e399ab` from `release/v3.0.0`.
The Linux SDK download passed its pinned SHA-256 verification. The local
recognition runtimes came from the verified 43624a26 bundle. The shared
core passed all 53 unit tests on the Vivo, including the French and English
empty-result messages for explicitly excluded voice and camera passages.
The separate compositor test for muting the duplicate while preserving
its replacement take also passed.

The selected build sources archived from that SHA had the checksum
`ecac3186a83114338c4c8660020cae2c74be7341ca8d8592c72448622efe6f57`.
The SDK, precompiled voice recognition runtimes and Cargo caches lived
outside the source archive. The build, release staging and GUI tests used
separate directories.

The bundle passed validation and the nine packaged hashes matched the copy
in Downloads on the Vivo. The Linux build, X11 QA account (`qa44`) and
Windows host (`linux-pass12`) had the same tarball. Both the extracted
editor and CLI identified themselves as version `3.0.0-rc.1`.

| Artifact | SHA-256 |
| --- | --- |
| Linux tarball, 134,433,323 bytes | `4fd2eb03d6f0d6576945ce7b8aa121595c758c8c634c9eb0e7faea7089e6f46d` |
| openscreen-linux | `c7f5d481a3a7f33feee76df479bee9ba22ba20ce07982e2c276e50410fc71988` |
| openscreen-cli | `4ab3d10cf5e041fa979fc3e52bd3e7d5c52c2093a86ce1548462e55968058275` |
| openscreen-mcp | `7b4a15287e031fca5fbe8180eb75654e22d4e9098a105799eb9797d4b48c7b6c` |
| openscreen-pipewire-helper | `2ee41084fe7bf6d390ae2c003424f6d004f70e9d273dfd40dcb1be7024501341` |
| GTK 1080p60 progress MP4 | `5a955adc8214c30941f5f7b166bd0fca3ff544c6e1f7a73b9d26f82376de63fe` |
| GTK duplicate captions MP4 | `863bdf7a61fe0ef8b1ef930b28ddc36fba938a131278879349264fbc55403497` |
| MCP narration MP4 | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` |
| MCP Whisper SRT | `427b7b5c4ee05ca88703fdd3fa53ae6ac6a8bc928382e1241815a826651116e4` |
| All six 16× CLI and MCP exports | `e6a76384374d52814b67e53f93e441e03d1fa425bce1750ad73252838e87a2df` |

### Checks on the extracted package

- **Linux and headless tests** — AppStream validation, Linux Clippy and
  44 Linux tests passed. The compositor dependency still emitted warnings.
  All 13 stdio tests passed in 17.79 s. The separate 16× probe decoded all
  six combinations of CLI and MCP with canonical, legacy and migrated
  projects. Each returned 24 blue, 12 red, 12 green and 24 yellow frames,
  and 3.008 s of audio with the expected 330, 440, 550 and 660 Hz tones.
- **Progress** — Export the migrated 2.5.0 project at 1080p60. The same
  bar in 16 screenshots advanced through 16, 161, 206, 244, 286, 318 and
  322 pixels, reaching 100% without a backward step. The file contained
  180 frames with 3.0 s of H.264 and AAC.
- **Excluded passages** — On a silent script with “two” explicitly excluded,
  click + Voice and + Camera twice each. Both actions kept “one” and
  “three” requested and “two” excluded. The repeat messages correctly
  acknowledged the exclusions in English and French. On the French UI at
  125% scaling, the contextual controls re-enabled both requests for “two”.
  The saved document contained three retakes with three camera requests.
  Generate opened the French voice and lip-sync settings before any paid
  work. The sample text was in French and the panel reported no camera.
- **Caption edit on a duplicate** — Replacing just the first “o” in “one”
  produced “One” between 1.0 and 1.4 s on A. The 1,140-frame export
  displayed “One two three” on A and “one two three” on D. The 320×180
  GTK export of the migrated 16× reference also matched all four colour
  runs and tones.
- **Trimmed hold** — This run placed a 1.5× speed range completely
  inside the first 1.5 s trim. The 38 s programme therefore measured
  36.5 s before inserting “final” at the end. Backspacing the five
  characters left the 0.4 s hold intact. Two Ctrl+Backspaces cut that
  hold and one more second on E. The player reached 35.5 / 35.5,
  the last visible row started at 34.5, and the exported H.264 and AAC
  agreed at 35.5 s with 1,065 video frames.
- **Mixed, excluded and blank transcripts** — With A–E and H, the
  camera request applied to B's three words. Turning it off then filling
  again left those three flags off. The contextual action restored them.
  A separate text-only project with every passage explicitly excluded
  returned the exclusion messages in English and French, retained three
  `keepVoice` flags and three false `cameraRequested` flags and added no job.
  An empty transcript prompted the user to type or transcribe first.
  A fully filmed and recorded version left all six ASR words intact.
- **Sound and speech** — Erasing the first three words on A yielded
  −160 dBFS over 1.05–2.15 s of the exported file, with −13.8 dBFS RMS
  on D. The margin restored the text and measured −4.6 dBFS peak.
  On C the recording ended automatically at 24 s after starting at 18 s.
  All five words appeared before review. Keeping the take gave −7.2 dBFS
  peak on playback. Undo removed it. Changing selection during a separate
  local transcription yielded 22 words on A and none on D.
- **Capture** — The 6.383 s X11 recording had 1280×720 H.264 at 60 fps,
  no audio and a system-owned clip. The cursor sidecar held 305 samples
  with two matching click and release pairs. No auto-zoom appeared in
  that short project. The final click was inside the one-second stop guard.
- **Migration, media and undo** — The 2.5.0 project returned 175 frames at
  1080p30 with the expected wallpaper. A WAV placed at 1.561 s rendered
  in the 320×180 output. Re-dropping the WAV added no video. Scrolling
  to item 41 enabled a new clip, reordering and two undo steps. Dropping
  A into the project with a terminal trim added the whole video at
  38.4–48.4 s raw, with six word references, AAC and the same camera file.
  On reopen the programme duration read 45.5 s.

The archive and 91 desktop screenshots are in the local `linux-pass12`
and `linux-evidence12` folders. The latter also contains the recorded MP4
and its cursor telemetry in `gui-fixtures-44.tgz`.

## Release branch at 5c1f76f5

**Partial. Hold promotion.** The Linux package came from
`5c1f76f5c9274ac6bf92e4f1c737b0a5256a0bec`. The diff from the preceding
build only touched the Windows and macOS clients. The selected source
archive had SHA-256
`21284be47d91f81a67a9cfb1221d6739bccb39b99db9811c5120dd5c0bc28591`.
The Vivo, isolated QA desktop and Windows host agreed on the tarball.
The extracted binaries reported version `3.0.0-rc.1`.

| Artifact | SHA-256 |
| --- | --- |
| Linux tarball, 134,436,355 bytes | `a9f18539c392faa30008341a9a3aabf87fe35453bfd71082c6b8dc99bece4e6e` |
| openscreen-linux | `7d8b7e9f58b9b4bbaf168a187d1c2f48d28552a6ab826934756ad60e282f2f13` |
| openscreen-cli | `4ab3d10cf5e041fa979fc3e52bd3e7d5c52c2093a86ce1548462e55968058275` |
| openscreen-mcp | `7b4a15287e031fca5fbe8180eb75654e22d4e9098a105799eb9797d4b48c7b6c` |
| openscreen-pipewire-helper | `7f9df9dd6efb4db54ab0021288aa0f90d1b7f6b7b21c059bae9efaa930d8bf10` |

### Linux build and execution

A warm build with separate Cargo targets compiled GTK in 3 min 39 s
and the capture helper in 54 s. In parallel the two headless binaries
took 5 min 15 s. AppStream validation, Linux Clippy, 44 Linux tests,
53 core tests and the focused compositor erase test passed. The
compositor dependency continued to emit warnings.

The 13 stdio tests passed twice, in 18.58 s from staging and in 21.14 s
after extracting the tarball. The staged and extracted directories matched
in a recursive file comparison. The narration MP4, Whisper SRT and six
16× CLI/MCP outputs reproduced the SHA-256 values listed for aedae1fa.

### Checks on the extracted package

- **Export and timing** — All 16 desktop samples were monotonic. The
  322-pixel progress bar filled through 16, 33, 71, 113, 151, 187, 232,
  270, 312 and 322 pixels during the 1080p60 run. The exported video
  had 180 frames with 3.0 s of H.264 and AAC. A second GTK export at
  320×180 and 24 fps preserved all four colour runs and frequencies.
- **Voice and camera** — A repeat fill kept “two” excluded while
  requesting “one” and “three”. Both controls reported the exclusion in
  English and French. The contextual commands on the middle word changed
  all three words to pending retakes with camera requested. Generate
  opened the French settings and showed the missing camera and provider.
- **Transcript and microphone** — The 38 s caption export preserved
  the isolated spelling edit. The repeat cuts after the final hold
  gave exactly 35.0 s and 1,050 frames with a separate speed range.
  The fresh A mute reached −160 dBFS while D remained at −13.8 dBFS.
  The margin restored A at −4.6 dBFS peak. C recorded from 18.0 to
  24.0 s, showed the transcript before review, and played the accepted
  take at −7.2 dBFS peak. The separate recognition run transcribed
  the selected occurrence even after switching to its duplicate.
- **Capture and media** — Leaving time after the second click yielded
  a 14.217 s X11 capture with 613 cursor samples, both click pairs
  and one auto-zoom. The 2.5.0 export produced 175 frames at 1080p30
  with the expected wallpaper. Media item 41 supported adding, moving and
  undo. Adding A after the terminal trim reopened at 45.0 s programme time.

The first time-based checks on the mute and 2.5.0 exports read the
previous export while the next build occupied the CPU. Those readings
were discarded. The checks above waited for a new file and its expected
duration. The first drag of A was also retried after the media grid
finished drawing. The archive is in `linux-pass13` and the proof is in
`linux-evidence13`, including `mcp-tar45.tgz` for the separate extraction.

## Release branch at 79b926b6

**Partial. Hold promotion.** The final Linux candidate came from
`79b926b654b38b2d0efad0e6740ecafb003d6302`. Only the Windows export
pipeline changed from 5c1f76f5. The selected source archive had SHA-256
`7fbbc7e618824a77b40b3679003ce4dcb37dfdd535496c69491caff243a7ca3c`.
The tarball checksum matched on the Linux build host, the QA account
and the Windows host. The separately extracted CLI/MCP folder matched
the Downloads copy in a recursive comparison. All nine manifest entries
passed including FFmpeg, Whisper, the font and the wallpaper.

| Artifact | SHA-256 |
| --- | --- |
| Linux tarball, 134,430,906 bytes | `fd0e051e59ada27d3ea135c9964d9ca17c7cbc3122c9f20625c1bf59cdaa6d04` |
| openscreen-linux | `600c18e4487a6688bebedaba0c3345a38c8e58eb600ee6617c71155e85b07eb4` |
| openscreen-cli | `4ab3d10cf5e041fa979fc3e52bd3e7d5c52c2093a86ce1548462e55968058275` |
| openscreen-mcp | `7b4a15287e031fca5fbe8180eb75654e22d4e9098a105799eb9797d4b48c7b6c` |
| openscreen-pipewire-helper | `1869cde3d3cf39ac3f9cfeefda422c031586dedf7946922daf772fe4513db9d5` |
| GTK progress MP4 | `5a955adc8214c30941f5f7b166bd0fca3ff544c6e1f7a73b9d26f82376de63fe` |
| GTK final hold and trim MP4 | `29cf390509a292c94caf9cc59031a413c41d1ea70dc31f9b49608dd7123b58f6` |
| GTK duplicate mute MP4 | `0e45f83a26887279d5f572f3f898edb104ee2a81231202f710ebc4cd79b57ca4` |
| GTK duplicate captions MP4 | `863bdf7a61fe0ef8b1ef930b28ddc36fba938a131278879349264fbc55403497` |
| MCP narration MP4 | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` |
| MCP Whisper SRT | `427b7b5c4ee05ca88703fdd3fa53ae6ac6a8bc928382e1241815a826651116e4` |
| All six 16× CLI and MCP exports | `e6a76384374d52814b67e53f93e441e03d1fa425bce1750ad73252838e87a2df` |

### Final package checks

- **Build** — GTK built in 4 min 06 s, the capture helper in 58 s and
  the headless executables in 5 min 47 s in parallel. The first GTK test
  build ran out of tmpfs space. Moving part of the test cache allowed
  all 44 Linux tests to pass. AppStream validation, Linux Clippy, 53 core
  tests and the compositor erase test passed. The compositor dependency
  emitted warnings.
- **Headless** — All 13 stdio tests passed on executables extracted
  from the tarball in 19.84 s. Six separate 16× CLI and MCP exports
  each contained 24 blue, 12 red, 12 green and 24 yellow frames plus
  the 330, 440, 550 and 660 Hz tones.
- **Export progress** — The 16-frame sample caught a brief backward step
  in the GTK progress bar on this package. The default 5% fell to 1%
  on the first frame callback, then advanced past 19%, 35%, 52%, 85%
  and 99% to completion. The 16× movie had 180 frames at 1080p60.
  Its 320×180, 24 fps counterpart reproduced the expected colours
  and tones. The initial display issue is still present in this RC.
- **Duplicate and timing** — A's caption began with “One”, D's with
  “one”, in the preview and decoded 38 s export. With separate speed
  and trim ranges, Ctrl+End reached 36 s. Typing “final” added 0.4 s.
  Plain Backspace left that hold behind, two Ctrl+Backspaces then
  removed the hold and one more second. The displayed end and decoded
  output both measured 35.0 s, with 1,050 frames at 30 fps.
- **Sound** — Three selected words and their audio were removed only
  from A. The exported 1.05–2.15 s interval measured −160 dBFS and D
  measured −13.8 dBFS RMS. The margin restored the words and audible
  playback at −4.6 dBFS peak. The microphone action on C stopped at
  24 s after starting at 18 s. Words appeared before the modal.
  The accepted take played at −7.2 dBFS peak and Undo removed it.
  Navigating from A to D during a new local transcription kept all
  22 words on A.
- **Capture** — The 9.433 s 1280×720 X11 recording at 60 fps contained
  457 cursor samples, both click pairs and one auto-zoom. The last
  sample included the HUD stop click. The test desktop was isolated
  and the capture controls appeared in the recording. The MP4 has
  SHA-256 `fc9b9eca4972648b278e6f0fb578e6640e26e6864ec44be478db77af3a043eb7`.
- **Migration and audio import** — The 2.5.0 project again rendered 175
  frames at 1080p30 with the expected wallpaper. The music import moved
  to 1.561 s and the six-second MP4 retained dimensions of 320×180.
- **Exclusions** — The mixed A–E/H project added camera requests only
  on the three words in B. Removing this request, refilling and then
  restoring through the contextual option gave three false flags,
  three false flags and three true flags respectively. On the silent
  text project, filling voice and camera twice kept the explicit
  exception on “two”. Re-including it set all three requests. With
  all passages excluded, both English and French runs preserved
  the exclusions and showed the expected message. Blank and already
  populated projects produced distinct messages and no jobs.
  With no key, Generate opened the French voice and lip-sync settings.
- **Media library and user audio** — Item 41 became reachable by
  scrolling. Dragging it onto the timeline added that clip. Reordering
  and two undo steps restored the starting video. Re-dropping the WAV
  left one music track. Dropping A after the terminal cut used the full
  38.4–48.4 s raw interval, the six word references, AAC and the same
  camera reference. The reopened timeline showed a 45.0 s programme.
- **Word and occurrence boundaries** — Replacing the middle letter
  in “two” with “o” kept “too” between 1.4 and 1.8 s as one word.
  D still displayed “two” after reopening. On fixtures with and without
  a final trim on A, the newly appended occurrence retained all six
  word references. Editing it after reopening left A and D unchanged.
- **Whole final clip** — Four consecutive Ctrl+Backspaces cut E's four
  seconds. The 34 s export contained 1,020 frames. After reopening,
  one click on the margin marker restored E. The transport showed
  38.0 / 38.0 and the next export had 1,140 frames and 38 s of AAC.
- **Diagnostics** — The speed test logged FFmpeg's deprecation of the
  `sample_fmts` option in the tempo filter. Format negotiation continued
  and the decoded 24 fps movie passed the four-tone probe.

The archive and checksum are in `linux-pass14`. The QA evidence includes
108 desktop screenshots, the two recordings of the final trim and its
restoration, probe logs and the X11 recording with its cursor telemetry.

### Limits of the Linux evidence

The 32 Transcript rows above cover the candidate series. The last build
was checked on the cases listed in this section. The remaining partial
rows and skipped cases still apply. In particular, access to the isolated X11
desktop did not give control of GNOME's Wayland capture picker or the physical
camera and microphone. A Pulse monitor exercised the real input path with
a known signal. Local Whisper and cached synthetic samples exercised the
offline workflow. No live synthesis or remote lip-sync request was made.
Provider spending, live navigation and cancellation, late jobs, full avatar
restoration and long-loop visual quality remain open. Linux translation
remains unavailable in this candidate. No updater or stable promotion was run.

The local evidence directory `linux-evidence14` contains `proof-46.tgz`
for packaged and build checks, `speed46.tgz` for the six CLI/MCP cases,
`gui-46.zip` for the desktop images, and the synthetic caption and
1080p60 progress exports. Frame and audio claims use decoded streams.

## Progress fix outside the frozen package

The follow-up at `6f994d8f1` starts the bar at zero, accepts only increasing
progress and reserves 100% for successful completion. The targeted test,
all 35 GTK library tests and Clippy passed. On the Vivo X11 desktop the
36 screenshots in `linux-progress-dev/screens-dev47.zip` show no reversal.
The measured bar in `progress-47.csv` includes widths of 0, 33, 113, 187,
267 and 322 pixels. The 1080p60 output contained 180 frames. SHA-256
`5a955adc8214c30941f5f7b166bd0fca3ff544c6e1f7a73b9d26f82376de63fe`
matches the package's output. Only progress reporting changed in this check.

## Integration package at 0037f412

This post-tag check covers `codex/rc3-native-integration` at
`0037f41230a6a0b98ccff2431dd6de2d95f7f85e` on 18 December 2026.
The tagged rc.1 package and its results above remain unchanged.

[Linux Actions run 50223857841](https://github.com/getopenscreen/openscreen/actions/runs/50223857841)
produced artifact `17194653786`. I matched its head SHA to the commit,
downloaded it with `gh run download` and verified the supplied checksum
on the host and the Vivo. The 179,245,443-byte archive
`openscreen-linux-native-3.0.0-rc.1-x86_64.tar.gz` has SHA-256
`1da4f28f7dd79c93e86d9e70956ef7a81a603b6320ac6cfb8b771d577e3e7bcb`.
The extracted executables report `3.0.0-rc.1`. I used a separate profile
on the Vivo's isolated X11 desktop under Ubuntu 24.04.4 LTS.

- **GTK progress passed.** The 16× speed region in a migrated 18-second
  project produced a three-second 1080p60 MP4. Across 26 screenshots the
  progress bar advanced from 0 to 322 pixels without reversing. Its distinct
  widths were 0, 19, 71, 122, 174, 225, 277, 318 and 322 pixels.
  Decoding yielded 60 blue, 30 red, 30 green and 60 yellow frames.
  FFmpeg logged a sample format negotiation warning. Each second of the
  decoded audio measured between −18.36 and −18.33 dBFS RMS. The MP4
  matched the SHA-256 in the preceding progress check.
- **TR3-03 playback passed.** In Transcript I dragged across “one two three”,
  then pressed Ctrl+Space twice to play and pause in each of Overtype and
  Insert. The playhead advanced and the selection remained visible. A
  comparison of the saved documents before and after each pair of presses
  found only `project.updatedAt` had changed.
- **Fractional frame timing passed.** A one-second blue clip precedes a
  25 fps clip with 10 red and 15 green frames. CLI and MCP exports at
  320×180 and 30 fps each yielded 30 blue, 12 red and 18 green frames.
  Both switched to green at zero-based frame 42 (1.4 seconds). The two
  MP4s share SHA-256
  `d23696c9267a5920528aecc7b88d00b3d975c7329650f6909bbb0629702a4a43`.
- **MCP-14 passed over stdio.** I replayed the assertions from
  `whitespace_keeps_its_anchor_without_scheduling_speech_or_camera` using
  the packaged `openscreen-cli mcp` and `openscreen-mcp`, then reversed
  writer and reader. A space and newline retained their word ID and range
  `[0, 2)` across sessions. Filling both media types scheduled no requests
  and review was empty. Replacing the whitespace with “Hello” requested
  voice for that word. No generation call was made.

The local `linux-integration-0037/evidence` folder contains the run and
artifact metadata, progress measurements, screenshots, saved projects,
stdio and frame probes, and their outputs. This targeted check did not
rerun the complete Rust harness or release checklist.

## Integration package at 81a4c470

On 18 December 2026 I checked the Linux package from
[Actions run 50227268239](https://github.com/getopenscreen/openscreen/actions/runs/50227268239)
on the Vivo's isolated X11 desktop under Ubuntu 24.04.4 LTS. The run and
artifact `17196733111` both identify `codex/rc3-native-integration` at
`81a4c470a966111b92315eba98c6982a2dc5f0c7`. The 179,236,556-byte tarball
matched its manifest on both machines. Its SHA-256 is
`b135a3d31708a103946abc63d5804cb44eceefe40ce69bb0716652bde6802f60`.
These results cover a post-tag integration build. The rc.1 record above
is unchanged.

| Version check | Observed result |
| --- | --- |
| OpenScreen menu and About dialog | Both showed `3.0.0-rc.1`. |
| Save Diagnostics | The ZIP passed its CRC check. The `appVersion` field in `diagnostics.json` was `3.0.0-rc.1` on Linux x86_64. |
| `openscreen-linux --version` and `openscreen-cli --version` | Both printed `3.0.0-rc.1` and exited with code 0. |
| `openscreen-mcp --help` and MCP `initialize` | Help and both stdio entry points reported `3.0.0-rc.1`. |
| `openscreen-mcp --version` | Unsupported flag. It printed `unknown flag` and exited with code 1. |

**Transcript and captions passed.** In the five-clip project, A and D
initially shared the same recording. I enabled captions, selected the
whole first word on A, replaced “one” with “One” and saved. I closed the
editor, reopened the saved project and scrubbed to A and D. The preview
and decoded MP4 both displayed “One two three” at 1.2 s and “one two three”
at 25.2 s. The first word retained its 1.0–1.4 s source timing on both
occurrences. There were no mute ranges or added audio tracks. No voice
or camera request was active in the MCP readback.

All three GTK exports contained 1,140 frames at 480×270 and 30 fps over
38 seconds. With captions off, both passages were clear of text and the
corrected project exported byte-for-byte identically to the untouched
fixture. The captioned export and both controls yielded identical decoded
48 kHz mono PCM. The first word measured −15.808 dBFS RMS on A and D in
all three exports, compared with −14.136 dBFS in the source.

| Output | SHA-256 |
| --- | --- |
| Captioned MP4 | `79fb4d22e1af298161948899795af6a5126f2ce8f568e96c8f4ff585d83a7cbe` |
| Both uncaptioned MP4s | `37587e6d80dcb07667b275d0f9e3a70043b4e203e1c8e3caa3c55fc591bf3170` |
| Decoded mono PCM, signed 16-bit little-endian | `a488d4cd5658a48b178ddf1ad6fba8bfb85f08f9b1db37ff56172e46dd2eebf9` |

The targeted MCP-14 whitespace assertions passed in both directions
between the packaged stdio entry points. The local
`linux-integration-81a4/evidence` folder contains version checks, screenshots,
saved projects, probe scripts, decoded frame samples and all three MP4s.

We rebuilt the Linux harness from the pinned crates tree
`4816fc4d9e84b22af7b1f66081ca30804a4979db` with `--locked --offline`
and `compositor-bridge`. The harness SHA-256 was
`158ab60b92eb6aa24e00ef0cd9170c016facfea11e9aca805336bfd0397c77b8`.
The full **14/14 stdio suite passed in 13.21 s** against the extracted
CI binaries with display variables unset. Local Whisper returned 22 words
and four cues for 9.408 s of audio. The 4.4 s test MP4 included all 110
frames at 25 fps using the Radeon 610M through Vulkan DMA-BUF. No paid
generation was requested.

| File | SHA-256 |
| --- | --- |
| CLI | `ef57802fe4d067f199b9ffe01def9a5f11d65d5a043d9c5a10bbe6ea3d1661ab` |
| MCP | `3b195c83d3eb2a4c1b79386698db67a4c38d08dd0ef7c4537d4a13f47ce4d6bf` |
| MP4 | `d108d78c59233b8257d5a23aa1a7ac5cd3eded01f8d34468010163436e4ac313` |
| SRT | `427b7b5c4ee05ca88703fdd3fa53ae6ac6a8bc928382e1241815a826651116e4` |

## Integration package at 1720b0e4

On 18 December 2026 the Vivo ran the Linux package from
[Actions run 50231532545](https://github.com/getopenscreen/openscreen/actions/runs/50231532545), artifact `17197164150`
for `1720b0e49e1d934641b247f211079aa7c87897f2`. We verified the Actions
ZIP digest and checked the 179,245,521-byte tarball against its manifest
both before and after transfer. This is a post-tag integration build.

**All 14 stdio tests passed in 22.81 s**, with no skips or filters. We set
`OPENSCREEN_MCP_BIN_DIR` to the extracted binaries and used the retained
`81a4c470` harness. The test source was unchanged in Git, blob
`ed29fa7c408ff09505c490daed50da36f06e7f61`. Local Whisper recognized
22 words in the English fixture and produced four cues. The MP4 used hardware
H.264 VAAPI and contained all 110 frames at 25 fps.

### Recovering all three words of a recorded take

The standalone MCP server imported a silent 10 s screen recording. We kept
a 73,410-sample mono WAV at 22,050 Hz starting at 1.75 s, with the text
“1, 2, 3.” We duplicated the clip, enabled bold captions and exported MP4,
SRT and WebVTT before erasure, after erasing all three words on the first clip,
and after restoring them. Each restore read the remaining markers again.
The three source positions were 1.750000, 2.998469 and 4.246939 s.

On `81a4c470` the restored text and subtitles matched but three audio fragments
remained. The stereo PCM first differed at sample frame 142,339, about 2.965 s.
On `1720b0e4` erasure silenced only the first passage. Restoration recovered
one contiguous take per clip with the original start, duration and WAV offset.
Each export retained 500 frames at 512 × 288 and 25 fps over 20 s.
**The restored stereo PCM matched all 3,842,048 decoded bytes**, including
AAC padding. The mono downmix, SRT and WebVTT also matched byte for byte.
The complete MP4 files were identical before erasure and after restoration.
Two additional `openscreen-cli mcp` checks covered restoring the three words
in reverse order and restoring only the middle word. Both produced different PCM
on the old package and byte-identical PCM and subtitles on the new one.

| File | SHA-256 |
| --- | --- |
| Actions ZIP | `9f1d51c59c0e863b9d1d25f6f3f4b8c1f9377558cda33a663f8ec81315e7c4b4` |
| Linux tarball | `2a1cc30dfc9810b041658875f69e4af2bfbb506c3e9f75b6ec7e37e485ba64fe` |
| CLI | `fac46fb86f52266c2c29cc9ea8773fd7adf9b316dc61ab190433f92dbf4b863d` |
| MCP | `67a209d3fa89652f83079ac896ca5fa9c3b2ca632df4aa2ec1ddf4b4e3787299` |
| Stdio suite MP4 | `d108d78c59233b8257d5a23aa1a7ac5cd3eded01f8d34468010163436e4ac313` |
| Stdio suite SRT | `427b7b5c4ee05ca88703fdd3fa53ae6ac6a8bc928382e1241815a826651116e4` |
| Original and restored 20 s MP4 | `f3bfa00ceabda7a4050fef753987d2dc5079ff8384e84c1512fea851a58bdf0f` |
| Restored 48 kHz stereo PCM, signed 16-bit little-endian | `5958a101e1ff770a1b3c18831b0a8029e3511ccc3f5363ccb8f0a4c7ffad80e1` |
| Restored 48 kHz mono PCM, signed 16-bit little-endian | `01980b1d0520baa3f0b749219144ea77803efeb38a76ce9d4063daa423214bd2` |
| Restored SRT | `4a328242a75f2198952f0bbda35a2c7640705cbcef2ddd2155be54dae49422a9` |

The local `linux-integration-1720/evidence` folder contains the run log,
fixtures, scripts, project snapshots and media. These were isolated SSH tests
without display variables or provider credentials. GTK interaction, device
capture and paid synthesis were outside this pass.

## Crop and rotation after 1720b0e4

Date 18 December 2026. Ubuntu 24.04.4 LTS x86_64 on the Vivo, isolated
1280×720 X11 desktop. The desktop lease was released after the replay.
The personal Wayland desktop and the rc.1 candidate were untouched.

**Result.** The GTK editor in the 1720b0e4 integration archive displayed
the wrong crop and applied an edit in the wrong direction. The compositor
exported the correct area from an unmodified document. The updated Linux
frontend passed the same interaction and export check on a local development
build. A fresh CI package with the fix still requires independent verification.

### Identity

| Item | Identifier |
| --- | --- |
| [Linux Actions run 50231532545](https://github.com/getopenscreen/openscreen/actions/runs/50231532545) | `1720b0e49e1d934641b247f211079aa7c87897f2` |
| CI archive SHA-256 verified before and after transfer | `2a1cc30dfc9810b041658875f69e4af2bfbb506c3e9f75b6ec7e37e485ba64fe` |
| Packaged GTK executable SHA-256 | `08cbe01c4918f61caf48c0645a69d7411af05b7a5eed5990f5ccab8001c71c19` |
| Local corrected GTK executable SHA-256 | `ae90e9296c5d4d2debb827ae5d71151277941d652b4d7550fe0f2b3193ab761c` |
| CLI control MP4 SHA-256 | `4308f155b7de82363723740540315dd3add154b8fffd547b86b4c28f1bddb065` |
| Corrected GTK export MP4 SHA-256 | `0222ee5945c58fcdc5c348325f9064f072e60e27727feef5a3f2cac975547d60` |

The six Linux frontend and test files and the shared document module in
the local build matched `4e7ed23c5e04c79c8f7e5a5e4eff9f680e5f8ae8`. That includes the
`AxcutClipCropRegion::rotated` helper from
the integration worktree. A later check matched the seven source hashes
to their blobs in `4e7ed23c5e04c79c8f7e5a5e4eff9f680e5f8ae8`. See
`crop-evidence/crop-sources.sha256`. Cargo
targeted the GTK debug build with debug symbols disabled. The corrected
executable used the archive's supporting binaries, resources and FFmpeg
libraries. The original package stayed separate.

### Reproduction and observations

The reference is the rotation suite in
`v2.5.0:src/components/ai-edition/EditClipModal.test.tsx` from line 362.
Use source space for persistence and the displayed picture for editing.
At 180° the displayed origin is (1 − x − width, 1 − y − height).

1. Build a 640×360 asymmetric pattern. Source pixels 64–383 horizontally
   and 72–179 vertically contain red and green above blue and yellow.
   A white corner marker is outside the crop. Put two two-second copies
   on the timeline with the same crop (10%, 20%, 50%, 30%). Turn the first
   copy by 180°. Leave the second copy upright.
2. Launch the packaged app with this project and click the first timeline
   clip. The four controls showed **10/20/50/30**. The preview showed the
   full upright picture including the corner marker. Advancing Left and Top
   by one point followed by Apply and Ctrl+S saved **11/21** in source space.
   The original CLI export at 640×360 showed the correct rotated crop,
   so this failure was localized to the editor.
3. Reopen the original fixture in the corrected GTK build. The English
   inspector showed **40/50/50/30** and the turned picture. Advance both
   origins by one percentage point and apply. The UI showed **41/51**
   and the saved crop was **9/19/50/30** within 1e-10. Apply 0°, then
   180°. All three saved documents retained the same source rectangle.
4. Reopen the saved project in French. It showed **41/51/50/30** and
   the 180° selection. Click the second clip. The unmodified copy still
   showed **10/20/50/30** and 0°. The compact controls and both action
   buttons fit in both languages. Transcript and Composition were reachable.
5. Export from the GTK interface at source resolution and 30 fps. The
   resulting 320×108 MP4 has 120 frames over four seconds. Four decoded
   RGB samples per frame yielded yellow / blue / green / red on frames
   0–59 and red / green / blue / yellow on frames 60–119 in reading order.
   The CLI control passed the same 120-frame check. The resolutions are
   different. The check compares quadrant colours and timing.

### Regression tests and limits

The focused test `turned_clip_crop_moves_in_display_space_only_on_the_selected_copy`
first failed with source x=0.41 and y=0.51. It passed after the fix.
The first full run lacked the repository wallpaper fixtures in the isolated
checkout. After the same revision's `public/wallpapers` was restored,
all 46 tests passed (36 library, 1 binary, 8 action replay and 1 integration).
Clippy completed successfully for all GTK targets with warnings denied.
The compositor dependency printed its existing warnings.

From `native/linux/openscreen-linux` with the pinned FFmpeg SDK available, I ran the following commands.

```sh
cargo test --locked --lib turned_clip_crop
xvfb-run -a dbus-run-session -- cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

The desktop pass covers the real inspector, save/reopen, the duplicate and
the GTK export. The separate snapshot-only modal was updated and compiled.
It was not driven interactively. The monitor used X11 with Cairo, without
the personal desktop or a hardware-specific rendering test. This targeted
check makes no claim about the full release checklist.

The local `linux-integration-1720/crop-evidence` folder contains the fixture, archive manifest,
15 desktop captures in `screens.zip`, the projects, test logs, both exports
and the decoded measurements in `results.json`. The two Python probes use
relative paths from the isolated QA directory. File hashes are collected
in `crop-evidence.sha256`.

## Integration package at e0134194

18 December 2026 on the Vivo running Ubuntu 24.04.4 LTS x86_64.
The GTK checks used the isolated 1280×720 X11 desktop. The existing 3.0.0-rc.1
package and its results were unchanged.

### Package identity

[Linux Actions run 50235090762](https://github.com/getopenscreen/openscreen/actions/runs/50235090762)
built `codex/rc3-native-integration` at
`e01341948f7446c668e502f61af61c9f3ff5593b`. Artifact `17198979209`
matched the run's head SHA. The ZIP matched the SHA-256 from the Actions API.
The enclosed archive, the file extracted by `gh run download` and the copy
transferred to the Vivo matched the supplied checksum. I started the
packaged `openscreen-linux` directly and checked the executable hashes
before and after the replay.

| File | SHA-256 |
| --- | --- |
| GitHub artifact ZIP | `b0af74931844acc552e4e02c7159022db5c2dd3055cc3d5cd3ef81be6ed93916` |
| `openscreen-linux-native-3.0.0-rc.1-x86_64.tar.gz` (179,259,455 bytes) | `4dff60a8539e0aa82ab5d7f30c33472b14094e8cecbd3f85dc9a1d8c848c9260` |
| GTK executable | `77a57f6d6c2925cd9169a1af49949f864fbf9942b0adf68723da365fcdbc8c83` |
| Packaged CLI | `054e451cf4d7a1b6677a53436ea62a6d5ec30eade478ae134dffaa2f6b793efc` |

### Rotated crop on duplicated footage

**Pass**. The baseline is the rotation suite in
`v2.5.0:src/components/ai-edition/EditClipModal.test.tsx` from line 362.
The asymmetric 640×360 source has four coloured quadrants in the selected
region and a white marker outside it. Both two-second occurrences initially
use a 50% × 30% source rectangle at (10%, 20%). Only the first is rotated
180°. The same GTK path on the previous `1720b0e4` CI build showed the
full upright source and saved the wrong direction of movement.

| Action in the packaged app | Observed result |
| --- | --- |
| Select the first clip in the English inspector | The preview shows the turned crop. The panel reads left 40%, top 50%, width 50%, height 30% with 180° selected. |
| Advance Left and Top by one step each, apply, save | The displayed origin becomes (41%, 51%). The saved source origin is (9%, 19%) within 1e-10. |
| Apply 0°, then apply 180°, saving each time | All three saved projects retain the same source rectangle. The preview turns with the control. |
| Close and reopen the saved project in French | The inspector restores (41%, 51%) at 180°. The four sliders and both action buttons fit without scrolling. |
| Seek to and select the second occurrence | It remains upright at (10%, 20%) throughout the test. The original fixture is unchanged. |
| Switch to Transcript and Composition after export | Both panels remain accessible. |

Four RGB samples per screenshot checked the quadrant order at six GUI
checkpoints. The GTK export at source resolution yielded 320×108, 30 fps
and four seconds. The packaged CLI rendered the same saved project at
640×216 and the untouched control at 640×360. Decoding all 120 frames
of each output showed yellow, blue, green, red in reading order on frames
0–59 and red, green, blue, yellow on frames 60–119. The pattern was
silent by design. The CLI logged missing audio and kept that silence.

**CLI size limit.** The extra CLI check at the exact GTK source size
(320×108) returned `Invalid export dimensions or frame rate`. The shared
CLI and MCP export path enforces the declared minimum of 180 pixels per
side in `crates/openscreen-mcp/src/tools.rs` and
`crates/openscreen-app/src/mcp_runtime.rs`. The second CLI run used twice
the original dimensions to preserve the same aspect ratio. The three
visual checks compare quadrant order and timing across different output
dimensions.

| MP4 | SHA-256 |
| --- | --- |
| GTK export | `0222ee5945c58fcdc5c348325f9064f072e60e27727feef5a3f2cac975547d60` |
| CLI export of the saved project | `12fab5da2cbf2de615a0a8fb2e55af8a1bd2d9a2e49cf4284a2927ced4deeaa3` |
| CLI export of the original fixture | `4308f155b7de82363723740540315dd3add154b8fffd547b86b4c28f1bddb065` |

### Offline cancellation tests

The source tests ran separately from an archive of the same Git commit
with Rust 1.97.1, an empty temporary home, Cargo offline and no provider
credentials. I ran the following command.

```sh
cargo test --offline --locked --manifest-path crates/Cargo.toml -p openscreen-app --lib fal_ -- --nocapture --test-threads=1
```

All four selected tests passed in 1.74 s. A loopback HTTP server verified
that cancellation targeted the accepted request. The test covered a queued
job (HTTP 200), processing (202) and rejected cancellation (400). Local
processing stopped in each case. The URL checks rejected unrelated queue
hosts and request IDs. The other cases covered progress and provider
configuration.

### Evidence and limits

The `evidence` folder contains the run and artifact metadata, checksums,
desktop captures and input steps, the fixture and saved documents, decoded
samples, all three MP4s, and Rust test logs. `package-evidence.sha256`
lists the evidence hashes. The GTK replay used Cairo on X11. It did not
exercise Wayland capture, physical devices, or the complete release suite.
No provider request was made. A live provider's billing or cancellation
semantics are outside the scope of the loopback test.

### Headless checks on the same package

**14 of 14 tests passed in 18.99 seconds.** None failed, were ignored or were filtered out.
The three extra audio restoration checks also passed on the Vivo running Ubuntu 24.04.4 LTS on 18 December 2026.

This pass used the Linux package from [GitHub Actions run 50235090762](https://github.com/getopenscreen/openscreen/actions/runs/50235090762), artifact `17198979209` for commit `e01341948f7446c668e502f61af61c9f3ff5593b`.
The SHA-256 digests of the tarball and the five extracted executables matched on Windows and on the Vivo.
`OPENSCREEN_MCP_BIN_DIR` pointed to the CLI and MCP binaries extracted from the package.
The `81a4c470` test launcher was reused because `narration_stdio.rs` has the same Git blob
`ed29fa7c408ff09505c490daed50da36f06e7f61` at both revisions.
It ran with `--include-ignored --nocapture --test-threads=1` in an isolated profile.
No display access, provider credentials or paid requests were used.

Local Whisper recognized 22 English words on one duplicate, wrote four timed cues
and processed a 9.408 s WAV. The hardware H.264 VAAPI export contained 110 frames in
4.4 s at 25 fps.

#### Restoring a recorded take on the first of two identical clips

The standalone MCP server imported a silent 10 s recording and kept a 3.329 s WAV
at 1.75 s for “1, 2, 3.” It duplicated the clip, enabled bold captions and exported
a reference MP4, SRT and WebVTT. Erasing all three words silenced only the first
occurrence. We read the remaining markers after each restore.

| Client | Restore order | Result |
| --- | --- | --- |
| `openscreen-mcp` | First to last | Identical to the reference |
| `openscreen-cli mcp` | Last to first | Identical to the reference |
| `openscreen-cli mcp` | Middle word alone | Identical to the reference |

The second clip kept its original word times throughout.
The 512 × 288 exports each contained 500 frames in 20 s at 25 fps.
All 3,842,048 bytes of decoded 48 kHz stereo PCM matched the reference, including AAC padding.
The mono downmix, complete MP4, SRT and WebVTT matched byte for byte in all three cases.

#### SHA-256 digests

| Artifact | SHA-256 |
| --- | --- |
| Linux tarball | `4dff60a8539e0aa82ab5d7f30c33472b14094e8cecbd3f85dc9a1d8c848c9260` |
| CLI | `054e451cf4d7a1b6677a53436ea62a6d5ec30eade478ae134dffaa2f6b793efc` |
| MCP | `dd4e8240f219c0c00f122bdfc4060c666ec7d1aa5d0c34a31a3da3bc4ab5ae91` |
| Stdio test launcher | `158ab60b92eb6aa24e00ef0cd9170c016facfea11e9aca805336bfd0397c77b8` |
| Stdio export | `d108d78c59233b8257d5a23aa1a7ac5cd3eded01f8d34468010163436e4ac313` |
| Whisper SRT | `427b7b5c4ee05ca88703fdd3fa53ae6ac6a8bc928382e1241815a826651116e4` |
| Original and restored MP4 | `f3bfa00ceabda7a4050fef753987d2dc5079ff8384e84c1512fea851a58bdf0f` |
| Decoded stereo PCM | `5958a101e1ff770a1b3c18831b0a8029e3511ccc3f5363ccb8f0a4c7ffad80e1` |
| Restored SRT | `4a328242a75f2198952f0bbda35a2c7640705cbcef2ddd2155be54dae49422a9` |
| Restored WebVTT | `20e36933f39ecf12923b0afc425c11d225fa2eccb8cdeaaeeecc0b4de2a4f1a9` |
| Evidence tarball | `ee46ef62d6aa62fdc633488290e32bc89f71fa0a5c5c7d8febd258d31ea98778` |

The evidence archive (`mcp-evidence/mcp-evidence-e013.tgz`) contains the stdio log (`mcp-evidence/evidence/run.QxQdLx/stdio.log`),
standalone MCP results (`mcp-evidence/evidence/fixed/results.json`),
CLI results (`mcp-evidence/evidence/extra/results.json`), scripts, project snapshots and media.
After transfer, we checked the archive and all 87 file digests.

## Integration package at db855c31

[Actions run 50241432611](https://github.com/getopenscreen/openscreen/actions/runs/50241432611)
built artifact `17201574111` from `db855c31e2b378cf02a50a62af91f0b00e990e10`. It is separate
from the frozen `rc.1` archive and from the local GTK parity build below.

| Artifact | SHA-256 |
| --- | --- |
| CI Linux tarball (`db855c31`) | `a64cea4cb08766326256878ba09615219dcc324be5a4810597583529b2fd1648` |

- Headless MCP16 stdio + local Whisper passed **16/16 in 13.20 s** (22 words, 4 cues, 9.408 s
  WAV) with zero source mutations.
- `Legacy [120,180)` and `LegacyCut [45,105)` at 30 fps passed with 997 Hz voiceover at
  `-15.40 / -15.39 dBFS`, muted 440 Hz screen track at `-138.32 / -141.27 dBFS`, exact
  SRT/WebVTT timestamps, and identical ON/OFF PCM. `replay.py new` vs `2928` negative control
  passed (997.01 Hz audible across `[750, 1750]` ms).

## Local Wave 2 GTK4 parity build at cd8ecd8fa

A separate local build on Vivobook (Ubuntu 24.04.4 LTS, isolated X11 1280 × 720 session)
verified commits `a3871cadf` (recording mute without erasing local mute ranges) and
`cd8ecd8fa` (brand logo, compact 32×32 SNI tray icon, cursor PNG sprites, light-theme
contrast, zoom preset label, 720p Edit Clip fit).

| Binary | SHA-256 |
| --- | --- |
| Local `openscreen-linux` (`cd8ecd8fa`, dev `debuginfo=0`) | `e26b1126817c261a9f96b616114605589912c31be90e7d31bbad3ef4059375ff` |

- **Automated checks:** `cargo clippy --lib -- -D warnings` passed with 0 warnings in
  `openscreen-linux`, and `cargo test --lib` passed **37/37** (including compact 32×32
  `decode_sni_pixmap` verification for idle and recording tray PNGs and
  `recording_mute_follows_the_document_without_erasing_local_ranges`).
- **Visual 22-screen & real-input X11 verification (Rusuban Vivobook desktop):**
  - Captured and inspected all 22 screens (`01_hud.png` through `22_dialog_shortcuts.png`):
    official emerald `openscreen-mark.png` logo in HeaderBar, real wallpaper grid + backdrop,
    crisp white Play triangle and visible Presets icon in Light theme (`05_editor_light.png`),
    all 7 real bundled cursor PNG sprites with `Size 3.60x` (`14_inspector_cursor.png`),
    restored `3.5×` 4th zoom level preset (`17_selection_zoom.png`, replacing blank button),
    and unclipped `Edit clip` modal at 720p (`18_edit_clip_open.png`, zero `AdwFloatingSheet`
    overflow warnings).
  - Live D-Bus `org.kde.StatusNotifierItem` inspection confirmed `Title = "OpenScreen"` and
    compact `IconPixmap` `32 × 32` (`4,096` bytes — down from an initial 1004×1000 4 MB
    payload caught on the first probe).
  - Real X11 clicks on Cursor rail → `prism-glow` → `Auto-hide when inactive` updated the live
    Cairo preview stage from `default` to the real `prism-glow` PNG sprite; saving persisted
    `legacyEditor.cursorTheme = "prism-glow"` and `cursorAutoHide = true` while preserving
    `audioMuteRegions`; relaunching hydrated `prism-glow` + `Auto-hide` and painted the
    `prism-glow` sprite immediately on the Cairo stage.
- **Skipped:** interactive Wayland GNOME/KDE portal consent, physical webcam/microphone
  capture, paid cloud generation (`allowPaid=false`), and fresh CI tarball qualification for
  `cd8ecd8fa`.

## Integration package at 6c0d19ab (Wave 3 filmed visual verification)

An exhaustive filmed real-input Computer-Use audit on CI build
[50266075871](https://github.com/getopenscreen/openscreen/actions/runs/50266075871) (`d5f3399c9`,
`1594.3 s`, `124` inspected PNGs) uncovered 1 P0 crash (`RefCell already mutably borrowed`
`SIGABRT` on clicking Zoom `3.5×`) and 12 P1 parity defects. Commit `6c0d19aba` fixed all
defect groups (`cargo clippy -- -D warnings` 0 warnings, `51/51` tests including Xvfb real
widget `3.5×` regression test), and [Linux workflow
50282634681](https://github.com/getopenscreen/openscreen/actions/runs/50282634681) built the
packaged tarball from `6c0d19abaad83efe5de23b84b9aa1a67aaeb944f`. It is separate from the
frozen `rc.1` (`79b926b6`) archive.

| Artifact | SHA-256 |
| --- | --- |
| CI Linux tarball (`6c0d19ab`) | `cc3503b5432e45f46339b8d633d3ed97df5b37a833097a202c9b5bb7bcc74520` |
| `openscreen-linux` | `d4a3b048cc7420318c003ae1a47ca8deb7bd2985525c787c75b88bd92a924313` |
| `openscreen-cli` | `c97a1ed8b5bc9abed7e9141a47436a68ea6cffa8a226a1b6472bfcc99fa178af` |

- **Out-of-the-box binary launch:** Verified `RUNPATH: [$ORIGIN/helper-ffmpeg]`, 100% resolved
  `ldd`, packaged wallpapers/locales/cursors/ffmpeg, and D-Bus `org.kde.StatusNotifierItem`
  (`32×32` ARGB pixmap) with **zero** `LD_LIBRARY_PATH` overrides or symlinks.
- **Filmed real-OS verification (Vivobook Ubuntu 24.04.4 X11 `1280×720`, `587.30 s` H.264,
  `42/42` PNGs inspected):** **13/13 PASS (0 P0/P1 failures, 0 crashes)**:
  - HUD removes bogus `Entire Screen` button and opens unclipped scrollable Language popover.
  - Inline project title rename persists directly to the opened `.openscreen` file on `Ctrl+S`.
  - Composition exposes `Gradient` (12 presets) and `Color` (16 swatches + hex, hiding
    `Animation`/`Blur`), `Format` presets, live Cairo `Frame: Window` (`Light`/`Dark`), and
    `Ctrl+Z` Undo.
  - Camera Layout renders `Dual frame`, `No webcam`, `PiP` + `Mirror webcam`, `Square`/`Original`
    + `Roundness`, 3×3 `Position` grid, and live mirrored `Webcam crop`.
  - Clicking Zoom `3.5×` stays 100% alive (`P0-1` closed) and zooms preview + pill to `3.50×`.
  - Real `Speed`, `Trim`, and `Annotation` (`Text | Arrow | Blur | Image` with live Arrow/Blur
    Cairo rendering) inspectors plus centered `Edit clip` modal (`Clip 1|2`, crop, rotation).
  - Captions rail shows `CC` icon with `Position`, `Customize`, and `Translate` (no preview
    stub); Export modal adds `GIF` (`15–30 fps`, `Size`, `Loop GIF`), `Esc` dismiss, and
    packaged `openscreen-cli` exported valid `14.000 s` H.264/AAC MP4 (`3,323,207` B).
  - 4-tab V3 AI Settings (`MCP | Chat AI | Transcription | Voice & Lip-Sync`) restricts Voice &
    Lip-Sync to `fal.ai` only (zero legacy Gemini/ElevenLabs/Kokoro/Piper/HeyGen/safeStorage);
    full Français localization (`Démarrer l'enregistrement`); clean `Nouveau projet` Empty State
    with disabled `Exporter` and zero leaked frames.
  - Minor `P3` polish notes: `Edit clip` bottom button row sits tight against the `1280×720`
    bottom edge by a few px; one EN placeholder remains in empty webcam crop.
- **Skipped (`Partial / Hold RC`):** interactive Wayland GNOME/KDE portal consent and live
  desktop tray rendering, AppImage/deb/Nix packaging + updater, physical webcam/mic capture, and
  paid cloud generation (`allowPaid=false`).

## Integration package at e25d7b5b7 (P3 polish + real Vivobook hardware pass)

[Linux workflow 50311356569](https://github.com/getopenscreen/openscreen/actions/runs/50311356569)
built the packaged tarball from `e25d7b5b7af320a96bd79e5c2b63e332538f99af`.

| Artifact | SHA-256 |
| --- | --- |
| CI Linux tarball (`e25d7b5b7`) | `d16478a7a3a3eeef077542fb0e7e1ce51ccc1c43d9622890c963593ab0ff572d` |
| `openscreen-linux` | `50dc0bc8a68067ea0cbaed6fc8462d1ae5dc8aaca2cf9c5d72f6273a2e50b174` |
| `openscreen-cli` | `c97a1ed8b5bc9abed7e9141a47436a68ea6cffa8a226a1b6472bfcc99fa178af` |

- **P3 visual re-verification (`vivobook`, X11 `1280×720`, zero `LD_LIBRARY_PATH`): 3/3 PASS:**
  - `Color` tab renders a 4×4 swatch grid + compact hex input with `0 px` inspector width drift
    (`x=876` pixel-identical to `Image`).
  - Multi-clip `Edit clip` bottom row (`Reset` / `Cancel` / `Apply`, `y=633..676`) fits cleanly
    inside the `1280×720` viewport.
  - Empty `Webcam crop` placeholder in `Français` renders centered `"Sans webcam"`.
- **Physical hardware pass (Vivobook Ubuntu 24.04.4: AMD Radeon 610M RADV Mendocino, integrated
  V4L2 `/dev/video0`, PipeWire physical mic `alsa_input.pci-0000_03_00.6.HiFi__hw_Generic_1__source`;
  isolated `/tmp`, all captured takes deleted immediately after probing):**
  - V4L2 `/dev/video0`: exact `webcam.rs` `LiveCameraPreviewStream` pipeline (`hflip,scale=320:180`
    RGBA) delivered `5,529,600 / 5,529,600 B` (24/24 frames), plus 3 s `1280×720` H.264 encode
    decoded exit 0 and deleted immediately.
  - `openscreen-pipewire-helper` X11 + real PipeWire mic + system monitor: selected hardware
    `"video": "vaapi"` (`"rejected": []`), captured `1280×720@30 fps` (`3.97 s`) + `48 kHz` stereo
    AAC (`3.93 s`), decoded exit 0, `ebur128` `I: -60.5 LUFS`, `Peak: -42.7 dBFS` (real physical
    mic floor), deleted immediately.
  - `openscreen-cli export` (720p30): `AMD Radeon 610M (RADV RAPHAEL_MENDOCINO)` Vulkan + dmabuf
    + **`h264_vaapi` (hardware, dmabuf)**, `usedCpuFallback: false`, **`162.01 fps`** (`120 frames`
    in `0.74 s`, `1,886,293 B`), decode exit 0, `I: -15.8 LUFS`, `Peak: -13.8 dBFS`.
  - `openscreen-mcp transcribeFile` (`ggml-small-q8_0.bin`): Silero VAD rejected 440 Hz sine tone
    (`"No speech detected"`, `0.80 s`) and transcribed `4.92 s` real speech WAV in **`3.48 s`
    (`1.41× RT`)** with word-level timestamps.
- **Skipped (`Partial / Hold RC`):** interactive Wayland GNOME/KDE portal consent on `tty2` and
  live desktop tray rendering, AppImage/deb/Nix packaging + updater, and paid cloud generation
  (`allowPaid=false`).

## Integration packages at 96cf3e87f & b9b2fe305 (Autonomous Updates, Diagnostics, Export Cancel & Deep Parity)

- **Live GUI Update Check, Diagnostics & Export Cancel (`vivobook` X11 1280×720, real OS input via Rusuban on `96cf3e87f`, CI [50319129500](https://github.com/getopenscreen/openscreen/actions/runs/50319129500), `openscreen-linux` `eb1b82d7…`): 3/3 PASS:**
  - **Local-feed `Check for Updates` (`OPENSCREEN_UPDATE_URL=http://127.0.0.1:8767/latest` -> `v9.9.9`):** **PASS.** Adwaita dark modal displayed `Update available: v9.9.9 (current v3.0.0-rc.1)` + `Open Release Page`, loopback logged `GET /latest UA=OpenScreen-Native/3.0.0-rc.1`, `Esc` dismissed cleanly.
  - **Live `Save Diagnostics` ZIP:** **PASS.** Wrote `1,428 B` archive (`0o600`, `zipfile.testzip() == None`, 3 entries: `diagnostics.json`, `settings-redacted.json`, `project-summary.json`), **0 secret leaks**.
  - **Live Export Cancel mid-render (`manual-e2e-checklist.md:861`):** **PASS.** Started 1080p60 MP4 export, observed live `.openscreen-mp4-3291466-1.partial.mp4` at ~10% progress, clicked `Cancel`: `0` `.openscreen-*.partial.*` files remained and `cancel_target.mp4` was not published.
- **Autonomous E2E + Deep Parity on `b9b2fe305` ([Linux CI 50322117466](https://github.com/getopenscreen/openscreen/actions/runs/50322117466), Vivobook AMD Radeon 610M `h264_vaapi` dmabuf): 5/5 PASS:**

| Artifact (`b9b2fe305`) | SHA-256 |
| --- | --- |
| CI Linux tarball (`b9b2fe305`) | `63ad6fdb451bda30f8cc97d0b72aa4de7e84272c84da8e9ef57baf88e7149c48` |
| `openscreen-linux` | `454b44b21c19e92ceefba1ade018e4ab1050a78a30e007420943e9a8058c138e` |
| `openscreen-cli` | `795e9e09f56babad00d1452e3d30e52e15e1191148996de1f2231e5569aca32a` |

  - **Speed + Trim + GIF + HTTP MCP (`e25d7b5b7`):** `h264_vaapi` `200.26 fps`, `210/210` packets (`0.0 ms` A/V delta, `0` `atempo` silence holes, `-15.9 LUFS` / `-12.6 dBFS`), 7 s colour-rich GIF (`0.974 s`, 105 frames, decode exit 0), HTTP MCP unauth `401` / auth `35` tools.
  - **Deep Parity (`b9b2fe305`, 5/5 `allPass: true`):** MCP-15 2× speed + trim SRT/WebVTT (`0.25–0.75 s`, `3.00–4.50 s`, `180/180` packets, embedded captions MAD `0.285/0.332` vs `0.000` gap); `16×` max speed (`68/68` packets, `0` silence holes); Glass Lens + Mouse Clicks with speed-region timing fix (`0.50 s: -29.81 dBFS`, old raw `1.1 s: -120.0 dBFS`, post-trim+speed `2.00 s: -29.71 dBFS`, `cursorShow:false: -120.0 dBFS`); imported audio bed (`-55.90 → -39.09 dBFS` fade-in, muted `-120.0 dBFS`); AI Camera Background ONNX Cutout (`60/60` frames, `h264_vaapi`, 0 errors).
- **Still open (`Partial / Hold RC`):** interactive Wayland GNOME portal consent on `tty2`, AppImage/deb/Nix packaging + in-place updater, and paid cloud generation (`allowPaid=false`).

## Real Wayland Hardware Pass (`b9b2fe305`) & Native `.deb`/`.AppImage` Self-Updater (`c4a30b6e6`)

- **Real Human Wayland Hardware Pass on Vivobook (`tty2`, GNOME `ScreenCast` portal + PipeWire + VAAPI, `b9b2fe305`): 2/2 PASS (all personal takes deleted immediately):**
  - Full screen Wayland PipeWire + VAAPI: `1920×1080`, H.264 `yuv420p`, `59.26 fps`, `10.82 s`, `7.06 MB`, decode exit 0, `618` cursor samples.
  - Window capture Wayland PipeWire + Audio: `1920×982`, H.264 `yuv420p`, `59.41 fps`, `8.47 s`, `839 KB`, AAC 48 kHz stereo, decode exit 0, `412` cursor samples.
- **Native `.deb`, `.AppImage`, Self-Updater & Record/Mic UX Fixes ([Linux CI 50394072125](https://github.com/getopenscreen/openscreen/actions/runs/50394072125), `c4a30b6e6`): 100% PASS on Vivobook:**

| Artifact (`c4a30b6e6`) | Size | SHA-256 |
| --- | --- | --- |
| `OpenScreen-Linux-3.0.0-rc.1-x86_64.AppImage` | 116.60 MB | `ca8b82c95dc7f7c8360a8408fa17d23ada6fa15dc1e36c83ebfdfaeb11b26035` |
| `OpenScreen-Linux-3.0.0-rc.1-amd64.deb` | 112.77 MB | Verified via `.deb.sha256` (`dpkg-deb -I` / `-c` valid, `3.0.0~rc.1`, `package-type=deb`, ONNX + Whisper + CLI + MCP) |
| `openscreen-linux-native-3.0.0-rc.1-x86_64.tar.gz` | 172.26 MB | Verified via `.tar.gz.sha256` |

  - Live `.AppImage` (`APPIMAGE_EXTRACT_AND_RUN=1`) on Vivobook reported `OpenScreen 3.0.0-rc.1`, polled local loopback `latest-v3.json` (`9.9.9`), background-downloaded & SHA-256-verified `OpenScreen-Linux-9.9.9-x86_64.AppImage` into `$XDG_CACHE_HOME/openscreen-updater/9.9.9/`, and **did NOT modify or swap the AppImage on quit (`NO_INSTALL_ON_QUIT_CONFIRMED`)**.
  - Unified Record tab (`record.rs`: 16:9 live camera preview, live 12-segment Mic VU equalizer, PipeWire `LC_ALL=C` default-first mic cleanup + OS-muted warning/Unmute button, immediate XDG `ScreenCast` portal `auto_start`, `Add to current project` toggle) + GTK4 Xvfb `--test-threads=1` suite passed.
- **Still open (`Partial / Hold RC`):** close remaining tracked `ui-spec` Linux P0/P1 parity gaps (`22 P0` including SNI `dbusmenu` tray context menu, Notes toolbar, Media drawer, Timeline tools/zoom, ONNX inspector toggle, Click sound, Whisper model manager).

## Integration packages at 15c9c8b59 & 6de8f6497 (100% UI ISO Live Computer-Use Visual Audit & Re-Verification)

- **Baseline Audit (`15c9c8b59`, [Linux CI 50417711682](https://github.com/getopenscreen/openscreen/actions/runs/50417711682), Vivobook Ubuntu 24.04.4 isolated X11 `1280×720`, staged in `/tmp/os3-visual-iso/`, `allowPaid=false`):**
  - Verified all 8 canonical `ui-spec` surfaces against v2.5.0 visual references (`openscreen-linux-native-3.0.0-rc.1-x86_64.tar.gz` SHA-256 `a331c9dcc6807e411ceb07ab7ba6fd85eea77683e20884a3838efb36ac0e6462`, `openscreen-linux` SHA-256 `c0791bd58956560fb80a2a4a226c5e5b659a9640aa1b2cce3ad2671be9ce7287`).
  - Live D-Bus `com.canonical.dbusmenu` `/MenuBar` `GetLayout` confirmed all 5 idle menu entries (`Open OpenScreen`, `Check for Updates`, `About OpenScreen`, `Save Diagnostics`, `Quit`) + live `Event(6)` opening `About OpenScreen`.
  - Uncovered **3 primary 720p defects + 1 batched polish group**: (1) **P0/P1** HUD Device Settings popover (`406×718` unscrollable) stayed `IsUnMapped` at `1280×720`, (2) **P1** AI Chat sidebar clipped `Configure AI Model` / `Reasoning` and hid `Send` off-bottom at `1280×720`, (3) **P1/P2** Avatar Script Studio footer sliced at `y=720`, (4) **P2** Media Source Detail pushed `Arrange clips` off-bottom at 720p, card dot stretched vertically, and `New recording`/`In timeline`/`Fit` did not refresh live on FR switch.
- **Converged Post-Fix Package ([Linux CI 50472452078](https://github.com/getopenscreen/openscreen/actions/runs/50472452078), `6de8f6497`, clippy `-D warnings` + GTK4 Xvfb + `ui_parity` tests GREEN): 4/4 Targeted Visual Re-Verification PASS (0 remaining actionable defects):**

| Artifact (`6de8f6497`) | SHA-256 |
| --- | --- |
| `openscreen-linux-native-3.0.0-rc.1-x86_64.tar.gz` | `0c432049769e56506c9b5265b14d5e0ee576664cc2ec87889bd058ef533de784` |
| `openscreen-linux` | `c61e2b514e1aae1b0812b25138bc35a5ca6fac8b07c9582e7f58785545ca3fd5` |
| `OpenScreen-Linux-3.0.0-rc.1-x86_64.AppImage` | `280d9bb33af21cd04f507ccef1fcf83a1516b331bf681fdec697a4e6774977fc` |
| `OpenScreen-Linux-3.0.0-rc.1-amd64.deb` | `97bcff1fb0a32138fe793f16da323047ed8f6733c17505480280f92f22e318fd` |

  - Verified live on `vivobook` (`1280×720` X11): HUD Device Settings maps cleanly above HUD showing 12-segment Mic VU meter, interactive Camera quality (`1080p/1440p/4K`), Countdown, Auto-zoom, and `Check for Updates`; AI Chat empty & expanded-steps states keep composer + `Send` 100% visible above timeline; Avatar Script Studio footer fits cleanly inside 720p; Media Source Detail keeps both bottom `Arrange clips` green pills visible with crisp circular status dot and live FR updates (`Nouvel enregistrement`, `Dans la timeline`, Timeline `Ajuster`).
  - Cleaned `/tmp/os3-visual-iso` + `/dev/shm/os3-visual-iso` and released Rusuban lease (`vivobook` probed `FREE`).
- **Environment / Scope Boundary (`Partial / Hold RC`):** Isolated X11 desktop QA session has no PipeWire hardware devices (`No microphone found` / `No camera detected` handled cleanly; real V4L2 `/dev/video0`, PipeWire mic, and GNOME Wayland `tty2` captures were separately verified at `e25d7b5b7`/`b9b2fe305`), and `allowPaid=false`.
