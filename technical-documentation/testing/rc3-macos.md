# OpenScreen 3.0.0-rc.1 on Apple Silicon

**Partial. Hold release clearance.** On 18 December 2026 the native app opened and edited
local fixtures, ran offline transcription and exported MP4 files. The OS denied screen
capture and microphone access. There was no physical camera test or authorized live
provider run. This log separates each tested image from later fixes. See the [frozen Mac package](#fourteenth-release-check),
[Transcript scenarios](#transcript-scenarios) and [remaining desktop work](#remaining-desktop-checklist).
The [release checklist](manual-e2e-checklist.md) covers the cross-platform decision.

## Environment and evidence

- Apple M1, 8 GiB, arm64, macOS 27.0.1 (26A434), 1920 × 1080 at 120 Hz, 1×.
  English and French UI. The available device selectors included OBS Virtual Camera and
  BlackHole 2ch. No system permissions changed during this run.
- Computer Use through Rusuban on the dedicated Mac console. The driver took desktop
  screenshots and sent pointer and keyboard events. Tests ran from packaged applications
  in disposable profiles. Shell tools prepared fixtures, started the applications and
  decoded the resulting files. The applications used local ad hoc signatures.
- The evidence index uses M numbers for screenshot sequences in the private QA folder
  `os3-mac-qa-dEdS7O` on the test host. The Mac working directory was
  `/tmp/os3-mac-qa.dEdS7O`. It includes build logs, project copies, raw exports,
  FFmpeg frame sheets and the headless evidence in `cliMac7`. Desktop screenshots stay
  local because the system can show unrelated windows. All times below are in seconds.
- The base project `TR3-base.openscreen` had SHA-256
  `da37dfcf90699f7fd16b47a1cd80f019b1f981fab005486011a2d9777041dab6`.
  Synthetic moving patterns stood in for footage. A (0–10) had speech and a camera,
  B (10–16) had different speech only, C (16–26) was silent, D (26–36) repeated A and
  E (36–42) had camera only. `TR3-stt` omitted B's words. `TR3-7` retained a 1.2 s typed
  hold H in the middle of “two”, a correction over C and the existing recording in D.
- The second fixture used a 0.4 s insertion followed by 4 s of moving MPEG-4 Part 2
  footage. Its synthetic cached voice is a tone, and its camera is blue. It tests layer
  application, removal and export. It cannot measure pronunciation or lip-sync quality.

## Tested builds

The integration snapshot `aaa66cfdc0228f4b0b1fdd1dc6d404eb7a3dd8a7` is called `aa66`
below. The source archives for the Rust and Swift builds matched that revision.
`sw*` labels are earlier working builds. `mig*` labels identify local retests that added
Mac fixes to `aa66`. A later source commit or CI image requires a separate run.

| Build | SHA-256 of OpenScreen-macOS-native.dmg | Scope |
|---|---|---|
| swb | `c0fa7ab17dfab4f17c0cc848388bc15fca0c22a1b35a3ff46aae18af93537b80` | Four-clip export retest |
| swd | `a56e1f447e5f402944251752230a76fca0146950476c6b7f04f7a8f9f999273a` | Continuous editor, holds and cuts |
| swf | `d71abf119acee97f3ee93fd9844f5afe643fe3f85c288f2bda2ac01af945dec5` | Local recognition, grouped cuts and configuration |
| swi | `910ea4f3998f5c1162dc1b84a48911fa4b24fed9431f7185c6bd07b75fc03002` | Preview, captions and permissions |
| swj | `9b5dacb8ca1db48bf667e7173d9013ff8e48d0ad1dd1061ee8b748e28bd0ef4b` | Caption migration, layers, MPEG-4 failure |
| aa66 | `846334feaf57ffa3f164cd99471a0c3b338ea9d71de99e92b4392c2b6d5fe333` | Frozen integration package |
| mig11 | `463ee32b8203668895c11ff0d6e1d929cb2d4009275a6d07b99af8e3698671e6` | Legacy V2 import and end of document |
| mig12 | `6374fc96e69a104f7840cd0f04be3551baea143c01408f0a4ee8fb1cf6549e4f` | Asset packaging and timeline clamp |
| mig13 | `120ca1e5e9f84d50b43f2ce4d271b674259fcd589afd8bce83641cf092ec54c9` | Shared preview framing and retained fragment identity |

The `aa66` disk image passed `hdiutil verify` and the app passed
`codesign --verify --deep --strict`. Its CLI identified itself as `3.0.0-rc.1`.
The packaged binaries had the following SHA-256 values.

| Binary | SHA-256 |
|---|---|
| OpenScreenApp | `82fa34b72ab3d22d1267c80d65939f2f186bce3f9a6be16b161a32053bcad682` |
| openscreen-cli | `c3b3faf5305ea972708b1c5e843b09afea039bb9f41a7d5842d4dc559dadd23c` |
| openscreen-mcp | `7e83569fba60b0afcebcc6ed4e443ab24514f511efd1a9869f22aff5cc7f4305` |

## Comparison with 2.5.0

Opened two identical copies of the original project envelope (`version` 2, `videoPath`
pointing to the same ten-second H.264 recording and an empty `editor` object).
Both copies had SHA-256 `9fab7e083ccccb5b54b74d07260695240bba7326f6757a3924394256063f7ffa`.
The installed 2.5.0 executable had SHA-256
`ac310b96c89b556268143fa520e2790da0340fee34eaeba66d9be3dc8777b410`.

1. Open a separate 2.5.0 profile. Choose the HUD editor, use Open project, play and
   export MP4 in 720p at 30 fps. M152–169 show the reference including visible waveform
   and default wallpaper. Save to a private test folder.
2. Open the copy in the `aa66` Mac application. M170–171 showed the empty editor.
   The strict document parser rejected the old envelope before media probing.
3. On `mig11` open the same untouched copy. M201–202 show the 10.0 s clip and export.
   The Swift loader now calls the existing Rust V2 converter, resolves paths and probes
   duration before editing. The original source file stayed unchanged.
4. Decode the two MP4 files. Both contained H.264, 1280 × 720, 300 frames, 30 fps
   and 10.000 s of AAC. The wallpaper was present in the decoded video and in the bundle
   at `Contents/Resources/wallpapers/wallpaper11.jpg`. Frames 15, 47 and 190 showed
   matching counter values. FFmpeg SSIM across all 300 frames was 0.989019.
   Decoding each audio stream as signed 16-bit little-endian PCM gave the same SHA-256
   `31eab968563ee2bbd6c1f695312736347d3509a3f847732781637a7408398d5e`.

| Export | SHA-256 |
|---|---|
| Legacy_25_720p30.mp4 | `a0eb5166a4d9790ce085577fc2fba49d2e02a9f53284de5400db6442a795a941` |
| Legacy_30_720p30.mp4 | `af6eb4fc043e78bb18a594e494fa632655a195098912da491647a12aebfbc91a` |

The V3 Mac timeline had no equivalent waveform on this project and required a manual
Transcribe click. The reference ran transcription automatically. This comparison covered
a single recording. Capture, imported music, effects and a complex 2.5.0 timeline still
need their own comparison.

## First failures and retests

| Reproduction | First result | Retest |
|---|---|---|
| Open Media with 16 assets and scroll past the last full row | Final row clipped behind the timeline, M15 | Scrolling reached the final card in M19. |
| Put four 24 s clips on one timeline and export 720p24 | Success banner, 24 s video with no audio, M29 | Shared compositor on swb gave 2,304 H.264 frames and 96 s AAC in `Native_QA_multi_Metal.mp4`, M36–39. |
| Cut a word in D, which reuses A, then save | Trim landed near 4.9 s in A instead of 44 s in D. Cmd+S failed to save, M56–59 | swf projected trims by occurrence, M76–80. Cmd+S persisted the draft on swj, M124. |
| Transcribe B from an MP4 | Recognition stalled for over three minutes, M61–65 | The decoder now writes actual PCM lengths into the WAV header. swf returned B’s words locally, M67–69. mig11 transcribed the imported recording, M205–207. |
| Open an older Mac draft with static caption ranges and export immediately | Captions visible in the editor were absent from the MP4, M93–97. Cycling captions temporarily fixed the output, M98–102 | swj migrated caption visibility when loading. Decoded captions crossed A, H, B, C and D without a manual toggle, M113–115. |
| Apply a cached camera to H and export the MPEG-4 recording after it | swj produced a 4.4 s file with 3.97 s of black video despite correct duration and audio, M140 | aa66 selected the software decoder for the unsupported input and VideoToolbox for H.264 output. No black interval, movement confirmed, M190–195. |
| End on a silent clip and use Ctrl+End | swj stopped one second early, M122–123. aa66 reached the end but suggested Overtype and rejected typing, M174–175 | mig11 suggested Insert at 10.0, kept all ten silent rows and added a 0.8 s hold at 10.0, M203–204. |
| Move the playhead into the last H, then remove H from its timeline menu | aa66 read 47.7 / 43.2, M185 | mig13 clamped both clocks at 50.4 / 50.4 after removing the 7.2 s duplicate, M211–212. |
| Play across A → H → A while the camera is visible | The background changed and the camera jumped when transport started, M129–131 | mig13 kept the wallpaper, video bounds and camera position across pause, play, a hold without camera and resumption. No synthetic cursor appeared on the sample, M209–210. |

## Transcript scenarios

These rows reference the [release scenarios](transcript-v3.md). A partial result identifies
the observed subset and the remaining work. Each observation applies to the build identified
in its evidence range. M41–66 used swd, M67–83 swf, M85–112 swi, M113–151 swj,
M152–169 the installed 2.5.0, M170–200 aa66, M201–208 mig11, M209–234 mig13 and M235–259 rc14p.
The later release checks were M270–313 on rc15, M315–329 on rc16, M331–363 on
mac17swc, M365–392 on rc17, M394–412 on rc18, M415–427 on a local executable,
M428–439 on 2.5.0, M440–463 on rc19, M465–509 on rc20, M510–558 on rc21, M568–612 on rc22 and M613–665 on rc23.
These ranges are cumulative.
The last image has its own test results [below](#fourteenth-release-check).

| Case | Result | Observation and remaining coverage |
|---|---|---|
| TR3-01 | Pass | A–E and H share one editable document. Selecting recorded, repeated and inserted clips kept the editor in place (M41–43, M53–55, M173, M183, M204). |
| TR3-02 | Partial | Word and pause seeks, C at 21.0, playback through a hold and times after trims worked. D’s programme time moved correctly after an upstream 1.5× speed region and a 1 s cut (M75–80, M209–210, M243–247). M376 exposed a trailing trim that extended the displayed duration. M394–398, M481–489, M538–548, M598–607 and M639–647 retested the fix with partial and full trailing trims. |
| TR3-03 | Partial | Accents, a drag spanning wrapped text, undo, redo, Ctrl+Home and Ctrl+End were exercised (M50–52, M127–128, M177–179, M203–204). M290–296 exercised Shift. M311–313 and M325 exposed missing clipboard commands. M331–334 passed copy, paste, undo and redo with accents after the fix. macOS intercepted Ctrl+Space to switch input sources. |
| TR3-04 | Partial | Context controls overlay text, selected words and dots with no duration stepper. The menu exposes Insert and Overtype. Hover timing for every shortcut remains unchecked. |
| TR3-05 | Partial | French and English, inspector and timeline resizing, scroll to the final word and stable timeline height worked (M116–121, M149–150, M182). Only a 1× monitor was available. |
| TR3-06 | Pass after fix | Overtype and restoration on the repeated occurrence left A intact (M53–55). On mig13, changing “one” to “One” in A and toggling voice on then off set `keepVoice` on A. D still read “one”. Decoded PCM up to 1.21 s was identical before and after the spelling change (M220–225). M345–348 confirmed the plan count. The extra space after a partial correction at M341–343 was fixed and retested at M365. |
| TR3-07 | Partial | Within “two”, project start, end after silence and continued typing in one H worked (M43, M125–128, M177–178, M203–204). The last-row regression was fixed. No microphone run. |
| TR3-08 | Pass | Text on the silent recording left duration at 42.0 and “déjà là” appeared over C (M75). M306–310 confirmed an explicit override in the middle of a word and in ample silence. |
| TR3-09 | Partial | Explicit Overtype and changing the suggestion at words, selections and gaps worked (M47, M54–55, M174–176). The driver has no Insert key. The AppKit test toggled mode with code 114. |
| TR3-10 | Pass | A 3.1 s shortage blocked generation. Extend grew the timeline from 52.0 to 55.1. Undo and redo returned 52.0 then 55.1 while preserving following words (M50–52). |
| TR3-11 | Pass | M214–219 replaced “go” at the end of H and “o” in A’s continuation with “merci”. Five character undos and redos restored then reapplied it. It appeared once, H kept its bounds, D stayed unchanged and the exported captions matched. M360–363 stopped unselected typing at the A/B boundary. |
| TR3-12 | Partial after fix | Erasing three words on D left the removed speech audible in the MP4 (M226–229). Backspace, selection erase and fully clearing an insertion retained the footage and duration (M43–46, M125–126). M235–238 verified muted words on rc14p. The fresh selection on the release branch muted every sample between words (M270–276). M297–301 exercised backspace. M471–475, M521–525, M586–589 and M633–638 verified the same edit again on the release branch. The driver maps Delete to key code 51. An AppKit test checked actual forward Delete and held-key repeat separately. |
| TR3-13 | Pass | Replaced “one” on D with “un”, then restored the original wording by its marker. An insertion returned to its typed text and silence (M54–55, M141–142). Rewrapping, saving, reopening and restoring D gave identical original audio (M230–234, M239–242). |
| TR3-14 | Partial | Repeated Ctrl+Backspace and a selection cut shortened playback, produced trims, and restored from the margin (M44–46, M179–183). The driver maps Ctrl+Delete to Ctrl+Backspace. M337–339 checked a cut across C and D. The AppKit test covered Ctrl+forward Delete. Hover on the marker remains unchecked. |
| TR3-15 | Pass | Backspace in a dotted pause collapsed it and the marker reopened the interval. A 1 s change was decoded on aa66 (M73–74, M196–199). M302–305 restored a complete cut and a nearby voice erase independently. M493–496 verified a 30-frame cut and restoration. |
| TR3-16 | Pass after fix | Inside H cut 2.3 s. Resizing from each edge retained the editor and changed duration from 48.1 to 47.1 then 46.1. Restoring gave 50.4. Removing H gave 43.2 and undo restored the clip (M179–186). The separate clock defect passed M211–212. |
| TR3-17 | Partial | M76–80 separated and rejoined a trim across C and D. M186–188 duplicated a 7.2 s hold, cut only its copy and restored it. M270–276 checked independent audio and M278–280 transcribed only the intended duplicate. M290–296 verified fragments in H, restoration after reopening and rejoining A. The driver sends drag and drop as a single action. A screenshot of the clip while held remains unavailable. M450–463, M498–508 and M549–557 checked adding the whole source, all six references after reopening, a tail cut and editing only the added copy. |
| TR3-18 | Blocked | macOS denied microphone access again at M320, M387, M476, M526, M589b and M622. The sensor-free bounds and silent-transport test passed on rc16. No Overtype capture, level meter, audition or kept take via desktop. |
| TR3-19 | Blocked | No approved live microphone for Insert and the two take choices. |
| TR3-20 | Blocked | No live microphone for capture cancellation, chunk ordering or immediate retry. |
| TR3-21 | Partial | M107, M320, M387, M476, M526, M589b and M622 displayed an explicit microphone permission error. Local file recognition completed (M67–69, M205–207, M507–508, M556–557). Live retry, silence, short take and recovery remain untested. |
| TR3-22 | Partial | New text, media requests, violet speech highlighting, separate camera indicators and independent captions were visible (M41–49, M141–148, M193–198). A full correction matrix on filmed speech remains. |
| TR3-23 | Pass after fix | Global voice and camera actions changed plan counts on mixed media and a typed hold (M47–49, M144–146). M349–358 verified repeated fill after explicit exclusions on B and a text-only project, including manually restoring requests. M511–517 showed P12 omitted the explanation in both languages. M568–580 on P13 and M613–627 on P14 verified both messages, a zero-job plan after exclusions, an empty script and a fully filmed clip. |
| TR3-24 | Partial | Reviewed missing setup and opened Voice & Lip-Sync with camera and microphone selectors and the 10 s prompt (M70–72, M109–111). Voice-only review on a silent clip required a sample or preset after the M354 fix (M367, M502). No fresh video reference, retake or second-project reuse. |
| TR3-25 | Partial | Camera-only review on unchanged B and cached camera-only confirmation over an existing voice were reachable (M70–72, M145–146). A complete source availability matrix still needs a working camera. |
| TR3-26 | Skipped live | Cached jobs applied, and switching panels did not prevent the update. They finished too quickly to validate concurrent work during a real paid request. No authorized paid run. |
| TR3-27 | Skipped live | No paid job to cancel or retry. |
| TR3-28 | Skipped live | Concurrent deletion, reordering and switching projects while a provider processes media require an approved provider test. |
| TR3-29 | Partial | Identical cached work returned after restoring layers. Caption style left both items reusable (M143–146, M191–194). Phrase, duration, model and reference invalidation still need a full matrix. |
| TR3-30 | Partial | Removing a generated camera restored absence, removing a voice restored silence and kept H’s text. Removing voice alone left the camera (M141–147, M198–199). Original filmed and kept-take recovery and loop transitions remain. |
| TR3-31 | Partial | Reopened saved multi-clip projects including H, D, edits and old captions. The V2 envelope passed on mig11 and rc16. Kept takes, imported music, effects and a complex 2.5.0 project remain. |
| TR3-32 | Pass | Decoded edited A–E and H on swj, then tested restoration and camera removal on aa66. The 1 s delta, retained sound and absence of captions were verified below. On rc15, M270–276 and M285–288 checked erasure, restoration and applied camera layers. M369–374 compared camera removal with identical retained audio on rc17. M400–412 on rc18, M471–475 and M481–496 on rc20, M521–525 and M530–548 on rc21, M582–612 on rc22 and M629–661 on rc23 confirmed the precise cut, restoration, caption and camera boundaries. |

## Decoded exports and headless checks

FFprobe checked streams, dimensions, cadence, length and frame count. FFmpeg decoded frames
on both sides of the holds. `silencedetect=n=-47dB:d=0.25` measured the gap during H at
1.333229–2.533437. `blackdetect=d=0.1:pix_th=0.1` detected no remaining black interval
after the decoder change. The following SHA-256 values refer to MP4 files, not screenshots.

| Export | SHA-256 | Observations |
|---|---|---|
| Native_QA_multi_Metal | `44b1e7f37d5fbb79790a153155902eb5bf23b13e6f0600dcca032313e111558a` | 96 s, 2,304 frames at 24 fps and 96 s audio |
| TR3_swi_Captions_720p30 | `86831a0a1efd4115142c9589e49bc8705bc1aadf68f12ea89b84212779c85c1a` | Failing old caption migration |
| TR3_swj_Legacy | `7d7ac36fc533d2bb3e08d42413a57dff3909333722a65ab9d385c6f6e48cc801` | 43.2 s, 1,296 frames at 30 fps. Captions returned at frames 32, 45, 81, 372, 682 and 863 |
| TR3_swj_Cache | `184cc2d4ecef2f1a8f363138d493630595791e189e298f2b86b63374b8c88493` | Failing MPEG-4 decode after H |
| TR3_aa66_Cache | `46e95e240f7ff399ffda96899c1a60dc4186e9a27effc5455096d29e83eb73e9` | 132 frames at 30 fps. Camera and “Bienvenue” at frames 3 and 10. Moving picture and no camera at 16, 24, 64 and 96 |
| TR3_aa66_Cut | `7ce5abe1916ae8033d0f76b4fa4937dc6c15dac978be9c04a3ddd2b4d3933c0e` | One silent second cut, 102 frames, 3.4 s |
| TR3_aa66_Restored | `764f7a3920e53c1ea71b8d078a9fb4baa78c5fc1d2dfaf71de2ef6e099378728` | Cut restored, camera alone removed, captions off, 132 frames, 4.4 s. The tone ended at 0.4 in all three exports |
| TR3_mig13_Correction | `021151bcbfb146ce4f3af7bba2adf14e58b75ac51a5c77f50cff4af46fefdb1e` | 50.4 s, 1,512 frames at 30 fps. Compared captions, camera and screen at frames 27, 65, 84, 387, 679, 845, 1220, 1360 and 1470 |
| TR3_mig13_Erased | `05ae602e7a389c3f6b52e5c11b638b266a2cc2b2f905035225fb19c41874356d` | D lost its words in the picture but retained the spoken recording. Mean levels over 250 ms at 27.86 and 28.30 were unchanged at −15.00 and −18.52 dBFS |

On `aa66` the [headless suite](transcript-v3.md#headless-companion-checks) passed MCP-01
through MCP-10 (nine regular tests and one opt-in Whisper test). The Rust test used
`openscreen-mcp` with SHA-256 `8d2d17752e361c72ccf859015332430360aa3a9e8514496b328728df3fe560e8`
and `openscreen-cli` with SHA-256 `3d1eee6be641d94b42bb797ffac1a7e12f2c7cf2ceaa8c2f9b7e59cfad5a2988`
before packaging. The 4.4 s MP4 had 110 frames at 25 fps (352.37 frames/s throughput) and
SHA-256 `0dbdc5a348bc1bd42e3d3c42cdc0f7ad84719cfe1e4165a6f0c7921471abd14a`. Local speech recognition
returned 22 words across four SRT cues. The SRT hash was
`a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c`.
This automated suite exercises both stdio entry points. It gives no desktop, microphone or
live provider coverage.

## Recheck of sound, speed and duplicate ownership

`rc14p` is an interim package built from `c790f2d96c4e70b4d9fc63f3c8e58e19f15e8e53`
with the shared compositor mute patch. Its DMG SHA-256 was
`6e8d9ca552413fe0a396d31deee12d052f36061d90aae5bd284dc77951a10796`.
The app SHA-256 was `c3aec22f052f4aa92d2da055bf33682ac118a11fad0dd7bc98fc90d1b87a920b`.
It passed image verification and 29 Swift app tests.

1. On `mig13`, select “one two three” on D, use Backspace, save and export. The file
   `TR3-13-erased.openscreen` recorded the ranges 27.8–28.2, 28.25–28.65 and 28.7–29.1.
   The original clip A kept the spelling “One”. The output retained all the spoken audio.
   Overtype “un” in the gap, resize the inspector to rewrap, save and close (M230–234).
2. On `rc14p`, open the erased project and export from the UI (M235–238) and CLI. Decoding
   both AAC streams to stereo 48 kHz signed 16-bit PCM gave the same SHA-256
   `6617459003869d2f920527916ffcea51e26cd382407d69ef958deac7af04902f`.
   The three 250 ms windows at 27.86, 28.30 and 28.74 now contained digital silence.
   The corresponding window at 0.66 on A held at −14.67 dBFS. The two 36 ms windows
   between D's words still measured −13.29 and −18.62 dBFS. This older project stored
   three distinct ranges. A new selection needs continuous muting across the gaps.
3. Reopen the overtyped project and click D's margin marker (M239–242). The original
   phrase returned, with “One” retained on A. The entire decoded PCM matched the
   pre-erase `TR3_mig13_Correction` at SHA-256
   `d540263230833e98fa4998dd8c57c021789ccda029b7999afaf45657c4a4ce5f`.
4. Insert a 2 s speed pill at 9.67564 and cut 20.2–21.2. The programme clock went from
   50.4 to 49.7 then 48.7. D moved from 27.8 to 27.1 then 26.1. Its decoded voice
   began at 26.139583, with 1,462 video frames over 48.733333 s and 48.733 s of AAC.
   The export progress total overestimated by about 21 frames. The inspector displayed
   a placeholder for speed, unlike the 2.5.0 preset and custom controls (M243–247).
5. Export the cached camera project as a 320 × 240 GIF at 15 fps. FFmpeg decoded all 66
   frames in 4.4 s (M249–251). Import an independent 810 Hz stereo WAV at 0.8, drag
   the gain slider to −13 dB and export twice, with the music enabled then muted
   (M253–259). Music was audible from 0.80075–2.800542 in the first export. Muting
   it retained the 0.4 s synthetic voice and left the rest silent in the second.
   Both voice windows at 0.05–0.35 measured 660 Hz and −16.44 dBFS. The 1.0–2.5
   window measured 810 Hz and −37.76 dBFS with music, and zero otherwise.

| File | SHA-256 |
|---|---|
| TR3_14p_UI.mp4 | `415d481480afaf9d825a69f181df9da1ae5152ff9fa5bd3f0280083939acf61f` |
| TR3_14p_CLI.mp4 | `6aafab1b5b22b02e0cda6c2de64776f6765cc886e6746b59f5abd22fa31cc4f1` |
| TR3_14p_Restored.mp4 | `62ae8bd16d7832f0a70509fa4244d68f47a6b416b872f687f62d5bc65206d10c` |
| TR3_14p_Speed.mp4 | `d345dddcc74c04bf4b67484b0c5770d91ceaab7aac42be03b26e673d07f7f303` |
| TR3_14p_Cache.gif | `22800757a73e1239baa26d9d198ef42fa477cac1767c79d182864199b4d39d57` |
| TR3_14p_Music.mp4 | `8ccfd60c77b23acf12ff693f0177c89c5209ebe1bd1f0264f83521b85370a8be` |
| TR3_14p_Muted.mp4 | `71ca53f73af6d5109a93947c06142032004278e3c76e0027f162e97815b0d697` |

The `rc14p` package passed 12 of 12 stdio checks including local Whisper, the VFR
hold, camera restoration and local reference readiness. `OPENSCREEN_MCP_BIN_DIR`
pointed to the actual packaged executables. The results are in `cliMac14p`.
The following values are SHA-256.

- CLI `d6ec6ff4eeb3e861f971aeff91870be0cbe918b668b70981ce553f726b7cac51`
- MCP `8519404e29c93a0a549cc13a0388adf4cc43bfa9d93cad95a79e3738c041f2cd`
- MP4 `4e8de9d4c21541038d8731d14c3f709dfc9cddc863fb8811967337b150e69d9f`
  with 110 frames at 25 fps, 4.4 s long.

## Mac speed inspector retest

The 2.5.0 `FloatingInspector.tsx` offered five presets and a custom decimal field.
The Swift equivalent restored the five presets and accepts both comma and decimal point.
The initial Swift build capped speed at 8×. The effective 2.5.0 range was 0.25–16×
according to `SETTING_BOUNDS.playbackSpeed` in `src/lib/projectDefaults.ts` and
`clampPlaybackSpeed` in `src/components/video-editor/types.ts` at `v2.5.0`.
The default was 1.5×. The field validated the input range before rounding to two
decimal places. A stale inspector comment overstated the upper limit.

In M261–265 (`rc14s` interim DMG SHA-256
`987add0c80c557ad92a48415cc140c37afe620da5338ca30ff51737314e620d5`),
clicking the orange region opened Speed. Selecting 2× changed 48.7 s to 48.4 s.
Typing “1,75” and pressing Return produced 48.5 s. The saved document contained a single
`1.75×` speed span from 9.67564 to 11.67564. `TR3_14s_175.mp4`
(`bb018e8527c690fa9a0a6ec8432d49cf11034f4b547ed2730b057176c25a2485`)
had 1,457 H.264 frames at 30 fps and 48.566 s of AAC. The difference from the expected
48.542857 s stayed below one video frame.

## Release branch verification

The first release branch Mac package used `release/v3.0.0` at
`aba007c303b129588fba22be8dfc4ff4feb64571`. The private evidence label `rc15` is
a local test identifier. The application version remains `3.0.0-rc.1`. The build used
Apple Swift 6.4, rustc 1.99.1 and the FFmpeg 8.1.2 macOS arm64 LGPL SDK. Git archives of
the frozen sources were extracted to a fresh directory, using the existing Cargo target
cache. No working tree files were overlaid. The local Whisper binaries came from the
installed 2.5.0 package. No speech model was bundled.

To reproduce, set `MAC_FFMPEG_DIR` to the SDK and `OPENSCREEN_STT_DIR` to the local
arm64 speech tools directory, then run these commands against the release tree.

```sh
bash native/macos/scripts/package-macos-native.sh --out-dir ../dist-rc15
hdiutil verify ../dist-rc15/OpenScreen-macOS-native.dmg
codesign --verify --deep --strict ../dist-rc15/OpenScreen.app
export OPENSCREEN_FFMPEG_BIN="$MAC_FFMPEG_DIR/bin/ffmpeg"
swift test --package-path native/macos/OpenScreenApp
swift test --package-path native/macos/OpenScreenCoreBridge
```

The 48,703,633-byte DMG passed `hdiutil verify`. The image was mounted read-only. The
app copied out via `ditto` matched the original bundle under `diff -qr`. Both copies
passed strict code signature verification. The local signature was ad hoc. There was no
Developer ID signature or notarization. Both the extracted app and CLI reported
`3.0.0-rc.1`. The DMG copied back to the test host had the same SHA-256.

| Artifact | SHA-256 |
|---|---|
| OpenScreen-macOS-native.dmg | `482cc33a6d6472007113bcf8a3ec34e43dc044f20f37b0e621fe888e6c892447` |
| OpenScreenApp | `7d3c88397c1daa70f7e0ad6283472fab659a9e15fff5675fa458d54cd29450bc` |
| openscreen-cli | `5b73821eda1d5d9a733e3688b863269f594af4e5c758fa6bc96acd70fb14e838` |
| openscreen-mcp | `aea87e4ce126b2cf142b40d4c419819d0424fc9e5e206bb2e9557fdcb3eef2de` |
| mcp-insert-export.mp4 | `063b78011fc2fec007e2cd5696952a23dd71ebaf8b63a933eef22838cbe905be` |
| mcp-whisper.srt | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| TR3_rc15_D.mp4 | `6590297a8548a115d115ea0d40b2a4c2a34efef111c07ece40351c280afd7148` |
| TR3_rc15_D_Restored.mp4 | `cfcd78a81f24af4fe55d211090ab6eec4b1cc555b3f405613dc2fee35055c404` |

- `rc15tests.log` covers 30 Swift app tests and 10 bridge tests. All passed.
  `rc15audio.log` covers the 56 passing `openscreen-compositor` audio tests, including
  mute of a single duplicate and preservation of the replacement take. FFmpeg reported
  deprecated format negotiation options in the tempo filter. The duration checks passed.
- `cliMac15.log` covers all 13 headless scenarios including local recognition, the final
  VFR frame and the read-only charge guard. The packaged executables passed 13/13 with
  zero skips in 20.66 s. The MP4 had 110 frames at 25 fps, 4.4 s, 52.10 frames/s of
  measured throughput on a shared test machine. This is a functional result.
- M270–276 used the app extracted from this image. Open a fresh copy of the clean
  `TR3-13.openscreen` fixture, select “one two three” in D and press Backspace. Save.
  The new selection produced **one** mute from 27.8 to 29.1 and no cut. The timeline
  stayed at 50.4 s. Decoding the MP4 gave zero-valued samples from 27.86 to 29.04,
  including both inter-word gaps. A stayed at −14.67 dBFS and D's next phrase stayed
  at −17.99 dBFS. Restoring D's three word markers removed the mute and returned all
  six original references. The full decoded stereo PCM matched the pre-erase SHA-256
  `d540263230833e98fa4998dd8c57c021789ccda029b7999afaf45657c4a4ce5f`.
- M278–280 used the `TR3-dup-stt` project, with two occurrences of untranscribed B.
  Select occurrence 6 and click Transcribe. Local recognition completed. Select the first B
  (occurrence 2) and save. Only occurrence 6 owned the six word references. Occurrence 2
  retained zero references and remained eligible for transcription.

- M282–283 changed a speed region to 2× and then entered “1,75”. The saved region ran
  from 9.6756447 to 11.6756447 at 1.75×, with a cut from 20.2 to 21.2. The editor showed
  48.5 s. `TR3_rc15_Speed.mp4` had 1,457 frames at 30 fps and 48.566 s of AAC.
  SHA-256 `2207fa5c19aca19aee6f8191a525a5510402da3f3ca0736f611bcc86d367ee7c`.
- M285–288 applied two synthetic cache hits and enabled bold captions. In the 4.4 s,
  132-frame `TR3_rc15_Cache.mp4`, the blue camera and “Bienvenue” appeared at frames
  3 and 10. The tone ended at 0.4 s. Frames 16, 24, 64 and 96 showed the moving MPEG-4
  source without the camera. SHA-256
  `d2e3d2a369aeb17b74f01797f6b0391d9b84bf320d7fe45c7eeb1108ff0b067b`.
- M290–296 inserted “This” inside “two” in A. Shift and the arrow keys selected “hi”.
  Ctrl+Backspace cut 0.1–0.3 in H, reducing 42.4 s to 42.2 s. After saving and reopening,
  the margin marker restored 42.4 s. The word list, segment text and inserted script all
  read “This”. `TR3-22-restored.openscreen` had SHA-256
  `11f8b73161d75fdc79eb97a217db3e4f7ae2f402c932af30232a62211fd9eed6`.
  Removing H through the timeline rejoined “two” in A, restored 42.0 s and left D intact.
- M297–305 exercised Backspace inside “three” and Ctrl+Backspace on the word. The
  Mac driver maps its Delete alias to the same key code as Backspace.
  A trim from 1.5 to 1.9 and a voice erase from 1.05 to 1.45 coexisted. The voice marker
  restored “two” while keeping the trim. After undo, the cut marker restored “three”
  while keeping the mute.
- M306–310 placed “déjà là” five seconds into C. Overtype kept 42.0 s. Switching to
  Insert in “déjà” left the duration unchanged until typing “FX” created a 0.4 s hold.
  Insert in ample silence at 23.4 added “Gap” as another 0.4 s hold. Total 42.8 s.
- M311–313 exposed a clipboard regression. Selecting characters, Cmd+C and Cmd+V into
  a pause produced no text. The next image reproduced this issue.

## Release retest of dictation bounds and legacy projects

The next archive came from `bd3387a019fe7ccac1c4ae9ba5cb2fd2f5f9fbeb` on the same
branch. Its source archive SHA-256 was
`144e1a0a4d8ce2f953bf7e8a28edf2a36fa60032c51bb1e7f144e2f59aff5e08`.
The `rc16` run repeated the package, read-only mount, bundle comparison, strict ad hoc
signature and version checks. The 48,709,340-byte image matched on both machines
(`mac-pass7`). Neither notarization nor a public upload was part of this test.

| Artifact | SHA-256 |
|---|---|
| OpenScreen-macOS-native.dmg | `a1e0b6c4c1dfd6f4e41bc97204236daea57b28a8b5b1803355521ed71fae0503` |
| OpenScreenApp | `63342bf8c356f3c0a57963e75d5bcaeea11e9d474d576f23343474a418652eb6` |
| openscreen-cli | `1ed487152a5ea1d118f331da28fa61f797c75e3112017e70eca49e9f221fd1ea` |
| openscreen-mcp | `ba6b24465b4e8bd5c0a372f9a6a434900f840c7bd1b2a7ca6d14880dbc56f5c2` |
| mcp-insert-export.mp4 | `680d536a79b42e0a4b1257ea0adbe5803d1c2949dcee859371f7c3ab7490d54e` |
| mcp-whisper.srt | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| TR3-23-erased.openscreen | `e9427e67aead17397e2fb3c69f062137d464fa60b4715613c5e988132c5c8c39` |
| TR3_rc16_D.mp4 | `e08fbfb7fbfc3b66e3e3c9b6f84c0dc7d60b3e97d11d81745c655375010b9b62` |
| TR3_rc16_D_Restored.mp4 | `1a7ad749f1e1a5dd0b4f195ff389f331609438918fccda7a9a8fdd4d997670a2` |
| Legacy_30_rc16.mp4 | `d85a746273828d6e3f8aa5b645c76add41864255825aa1f86b2619a8407d3c36` |

- The 31 Swift app tests, 10 Swift bridge tests, 56 compositor audio tests and core
  recording-limit test all passed. The new sensor-free test covered selected speech,
  a nearby trim, overshoot, fixed-frame insertion and cancellation without changing
  playback gain. The Mac bridge uses `Editor::target` and `narration::recording_limit`.
  The recorder receives the limit. Its clock moves the picture with audio transport
  stopped. Live recording remains blocked.
- `cliMac16.log` recorded 13/13 packaged headless tests, zero skips, 22.57 s.
  Export produced 110 frames at 25 fps over 4.4 s, at 47.52 frames/s of throughput.
- M315–319 repeated the fresh selection, save, export, three marker restores and export
  from the mounted copy. The sole mute ran from 27.8 to 29.1 in D. Both files had 1,512
  frames at 30 fps and AAC. The 27.86–29.04 window was zero, and A and the next phrase
  retained their levels. Frame 845 lost “one two three” and then regained it. Restored
  PCM matched `d540263230833e98fa4998dd8c57c021789ccda029b7999afaf45657c4a4ce5f`.
- M320–323 showed “Allow microphone access in System Settings.” on D. The recording
  source list reported “The user declined TCCs for application, window, display capture”
  with zero screens and windows, even after refresh. No OS settings were changed.
- M327–329 loaded the same unmodified legacy envelope used in 2.5.0. Both 720p30 exports
  had 300 frames, 10 s of AAC and identical decoded interleaved PCM with SHA-256
  `31eab968563ee2bbd6c1f695312736347d3509a3f847732781637a7408398d5e`.
  FFmpeg SSIM across all 300 frames was 0.989019. Frames 15, 47 and 190 showed moving
  footage, the default wallpaper, rounded corners and a shadow.
- M325 reproduced the clipboard failure. A subsequent local package, `mac17swc`,
  SHA-256 `e519202eeaf13144295f36af0bcfb149eb0b214cbc5508990d67d9a43e62eccc`,
  routed clipboard actions through the active transcript editor. Its 32 app tests passed.
  M331–334 copied an ASCII fragment and then “déjà là” to a pause. The accented words
  survived saving, disappeared on undo and reappeared on redo. Duration stayed at 50.4 s.
  M335–336 confirmed that macOS intercepted Ctrl+Space to switch keyboard languages.
  The original French input source was active at the end of the check.

## Further editor checks before the next release build

The local `mac17swc` application ran the following cases. Its underlying Rust
projection was the one used before the partial-word fix. The packaged MCP from
`rc16` read copies of the saved documents for independent verification.

- M337–339 selected the end of C and the beginning of D. Ctrl+Backspace reduced
  playback from 50.4 to 47.5 s. One 2.9 s pill represented two source intervals,
  C at 9–10 s and D at 0–1.9 s. Restoring from the margin, undo and redo gave 50.4,
  47.5 and 50.4 s respectively.
- M341–343 found a spelling regression. Selecting only the initial “o” in “one” and
  typing “O” in Overtype yielded “O ne” in both the editor and its captions. The
  stored words split at 0.733333 s. `getNarration` returned the extra space too.
  M345–348 verified that selecting the whole word produced “One” in A and kept
  “one” in D. The initial review showed no pending media. Enabling voice requested
  one voice and one linked camera job on A. Disabling voice again cleared both.
- M349–351 used camera fill on B. Review showed 2.7 s of camera work with A as
  the reference and the existing audio retained. Excluding “Switch” reduced the
  planned work to 2.2 s. Repeating fill kept that word excluded. The saved
  projection confirmed camera requests only for B's other five words.
- M353–358 used `TR3-onlyC`, a ten-second H.264 recording with no audio stream or
  camera, verified via `ffprobe`. Overtype at 2 s added “One two three.” and kept
  10 s. Selecting camera required a 10 s reference. Excluding “One” from voice and
  camera and repeating fill left both requests off for “One” and on for “two three.”
  Local word controls restored the requests. Voice-only review incorrectly promised
  a clone from a clip that had no audio. No generation ran.
- M360–363 started Overtype without a selection at 9.3 s in A. Five words stopped
  at 10 s. B and D retained their original words. The active draft needed another
  1.5 s. Saving and reopening preserved the words in the selected 0.7 s, dropping
  the active draft warning. The review offered 0.7 s. The audio fitter would speed
  up a longer voice to match this interval. Use Extend before leaving the draft
  when preserving a natural pace matters.
- The driver sends neither held repeats nor the physical Insert and forward Delete
  codes. An additional AppKit test sent codes 114, 117 and 51 directly to the
  transcript, including repeated Backspace after the last letter disappeared.
  The insertion kept its duration and acquired no trim. Ctrl+forward Delete then
  created a trim. The 33 app tests in `mac17swkeys.log` passed.

## Eighth release check

The DMG in the private `mac-pass8` directory came from
`5a2519b5e8695bf75e12a889e3fc1c45ade9ce75`. The archive SHA-256 was
`dcb1470ffff6f7ed708535c92ca493a75fa79254cb3e7e2ee657bfa87fa1b0a7`.
The 48,699,904-byte image passed disk, signature, extraction, version and host
checksum checks. Its local log prefix is `rc17`. Measurements and synthetic videos
are kept separately in `mac-evidence8`.

| Artifact | SHA-256 |
|---|---|
| OpenScreen-macOS-native.dmg | `cce44769f76f172759e629506ccb30ca5f308c316749f5a7b35302332ee6fcac` |
| OpenScreenApp | `6db64c4806049e3285f4022e32e771fec95492ddb656867ba72c969a58e408b8` |
| openscreen-cli | `9e36ab972e9cf1fb2b4abc15f3af88a1f054ce405211fc13dbd25c15d2e67e91` |
| openscreen-mcp | `f8094ae058600b041304ec6184713ca2cf0b8d02f2236fd9cedeb8d38dc3b249` |
| mcp-insert-export.mp4 | `f0ae0753b3de21d8b88b15a53c0eb671b7043abc1762813dd08bd5c935b16e26` |
| mcp-whisper.srt | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| TR3_rc17_Cache.mp4 | `a90f45be1af56119695a19dffefdb0cc85847d08ddf3fac7969f08b078f3547e` |
| TR3_rc17_CamOff.mp4 | `268d6b1b9d04927d12deddf410ce12c5d585e2b7a7ff9f92aa91a6aa8e1de9c2` |
| TR3_rc17_E.mp4 | `d5f062235e9b01e8c253cce1273a9f64423be95da6eda5b3f25932490c0f1509` |
| TR3_rc17_D.mp4 | `c06ae16acc06321c9f83dbbf2aa2b17005506cea6a3b8847a01d8f9b69125d4f` |
| TR3_rc17_D_Restored.mp4 | `951fa3fb78ce8bae4da6f35cbc9c8d7ee49b177fc21ba4145987380399d2c93e` |
| TR3_rc17_Speed.mp4 | `f7851e78ccd7fd0e38115a6d49c73da944d1e7389ba7d91143ba1b9f1c01e9ec` |

- The 33 Swift app and 10 bridge tests passed. The packaged CLI and MCP passed
  13/13 in 19.47 s, including 320 × 180 landscape and 180 × 320 portrait exports.
  The headless MP4 had 110 frames at 25 fps over 4.4 s. The local Rust checks passed
  62 compositor audio tests, one microphone bounds test, three Rust Mac bridge tests
  and three offline worker tests covering cancellation, retry, duration adjustment
  and camera replacement.
- M365 typed “O” over only the first letter. The saved first word became “One” over
  0.6–1.0, with its original text “one”. D stayed lowercase. Captions and `getNarration`
  matched. M367 repeated voice-only review on a video-only source. The dialog asked
  for a key and a recorded sample or preset voice. It no longer promised a clip clone.
- M369–374 applied two cached outputs to H, exported, removed the generated camera via
  its marker and exported again. The camera appeared only over 0–0.4 in the first
  file. The word “Bienvenue” remained legible in both, followed by moving MPEG-4
  footage. The two 4.4 s files had the same decoded PCM SHA-256
  `658c1665f96cf536756ef0a5ca046891cfa8f1c2f23b923c2b6e6601b30bb486`.
- M376–378 exposed a transport discrepancy. A 1.4 s trim at the end of E on a 42 s
  project produced a 40.6 s MP4 (1,218 frames at 30 fps). Clicking in the trimmed
  tail showed 41.4 / 42.0 in the editor. The next revision targets both time fields.
- M380–384 repeated a fresh three-word erase in D. The 50.4 s, 1,512-frame exports
  passed the zero-sample and restored-PCM checks. Saving the mute alone gave
  `TR3-34-erased.openscreen` with SHA-256
  `93efb041de958a89fd6c1c94c052a801c0f6ef0c790acba7abc3a7d49aadcf7f`.
- M385–386 copied “déjà là” into a pause, saved, undid and redid the paste. The
  stored projection showed both accented words twice. M387–389 repeated the live
  permission checks with the same microphone and screen capture denials.
- M390–392 selected 2× and then entered “1,75”. The inspector saved 1.75× for
  exactly two raw seconds. With the one-second cut, the export had 1,457 frames
  at 30 fps and 48.566 s of AAC.

## Ninth release check

The exact tested source was `release/v3.0.0` revision
`b052770bfdcc4a49ba415304f709db7807a96375`.
The Mac source archive SHA-256 was
`d6f0d98a1d880f1c4e61cd218ba17a489f7ec3fa7a6c6c2ea5f71cc2d7d492bd`.
On both machines, reading its stored commit with `git get-tar-commit-id` returned
the same revision. The local name `rc18` identifies this test run of `3.0.0-rc.1`.
It does not indicate a new public version.

The distribution folder `mac-pass9` holds `OpenScreen-macOS-native.dmg`, its SHA-256
file, the executable manifest, the revision and the extraction verification log.
`mac-evidence9` holds only synthetic outputs, metadata, measurements and test summaries.
These folders are private to the test host. The test driver captured the packaged app
extracted from the mounted image. Both command-line entry points ran from that copy.

| Artifact | SHA-256 |
|---|---|
| OpenScreen-macOS-native.dmg | `433cc732aed2319826f677d9eef9a7f75fc06a70691ef254ca38168f641ab8a2` |
| OpenScreenApp | `efd09375350d1fd54df3c77565bf7d5c18e47d3dffbe018270479299036b4548` |
| openscreen-cli | `b01b1e0ce007b3078b3bb4014b69cd76aba3195c1a186f7e0be2a7ce715e39e2` |
| openscreen-mcp | `686a5b08800c9cdb6c776a862fb9c42dbb97b4cede4030f0fe902806ca544f4a` |
| mcp-insert-export.mp4 | `01aa4517d0648430c03fe9a2a332ac782f4d43b0aaebcf99dfcc4e877a9f794e` |
| mcp-whisper.srt | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| TR3_rc18_Cache.mp4 | `437ee9c8fd871253a438ec419955e098e8ec269af2f90000064b46c1842449f1` |
| TR3_rc18_CamOff.mp4 | `ef472b787452063a5dd6f2535f2f8e28647c379f51af8c2155c937671a854863` |
| TR3_rc18_Cut.mp4 | `5d47babfebdad439fbc1b69c0d5f25356d52dc1aec1525f0221332c7c8540a5c` |
| TR3_rc18_D.mp4 | `ac58d7594c094cbb2c8d0c267593e9dd1548a7f1630bf9ae332c8cfd86e54c3b` |
| TR3_rc18_D_Restored.mp4 | `ea17c61e53098b386ecae04b77ed9a11c558c2ea30b9ed91f74c776335fd2ef5` |
| TR3_rc18_E.mp4 | `b54c3d8f0876a794e70764bd018187a913bad97e45f3d2673e7e486a45460a42` |
| TR3_rc18_FullE.mp4 | `5c9df5eee04f0566b4c62969832774a3b3ed6f59904b0c04a3c4a6fc2cc23525` |

- The 48,700,603-byte DMG passed image verification, a read-only mount, a recursive
  comparison of the extracted app and `codesign --verify --deep --strict`. The signature
  is ad hoc. The app and CLI reported 3.0.0-rc.1. Swift passed 33 app and 10 bridge tests.
  Rust passed 51 core library tests and 62 audio tests.
- The extracted CLI and MCP passed all 13 headless scenarios in 8.83 s with the local
  Whisper model. The MCP file held 110 frames at 25 fps over 4.4 s, 1,151,018 bytes.
  Rendering took 0.975 s on this machine.
- M394–398 repeated the trailing cut regression. Trimming 4.6–6.0 on E in the 42 s
  project previously let the transport advance past 40.6 s. Seeking in the removed tail
  now shows 40.6/40.6. Removing all of E and applying 2× at 1–3 gives 35.0/35.0.
  The two 720p30 exports contained 1,218 and 1,050 frames with matching AAC durations.
- M400–404 selected “one two three” on D and pressed Backspace. The saved project
  `TR3-38-erased.openscreen` had SHA-256
  `fd60065a8dd9bda6b97875d658cef480b9ec358d4032d1f53a476bc737f09844`.
  Its single mute spanned 27.8–29.1. All samples at 27.86–29.04 were zero. A retained
  −14.67 dBFS and D's next phrase retained −17.99 dBFS. Restoring D brought back the
  caption on frames 834–872 with the original picture and camera on either side. Both
  outputs lasted 50.4 s with 1,512 frames. Restored PCM matched the pre-erase
  `d540263230833e98fa4998dd8c57c021789ccda029b7999afaf45657c4a4ce5f`.
- M406–412 applied two local cache hits, enabled captions and removed a 1 s pause.
  Frames 11 and 12 bracketed the end of the held image, blue camera, “Bienvenue” and
  tone at 0.4. The cut changed 132 frames to 102. At 96 × 54 RGB, the mean absolute
  difference between the two exports was zero at frame 71. Frame 72 matched the
  original 30 frames later within 0.25 per channel, compared with 12.12 at the
  unshifted time. The margin marker restored the second. Removing only the camera and
  disabling captions restored the unobstructed footage. The two 4.4 s files had the
  same decoded stereo PCM, SHA-256
  `658c1665f96cf536756ef0a5ca046891cfa8f1c2f23b923c2b6e6601b30bb486`.

## Tenth release check

The exact tested source was `release/v3.0.0` revision
`0eb4370a2c0a3ec1d7979d35353c460dcd18af78`.
Windows and macOS both read this commit ID with `git get-tar-commit-id` from the
source archive, SHA-256 `32247ce6710733c2a88f2c9b83789b58b0b2ac8500943e486a75c0ca91c0a49c`.
The local run name `rc19` still identifies version `3.0.0-rc.1`. The distribution
and its checksums are in `mac-pass10` on the test host. Synthetic outputs and
measurements are in the separate private `mac-evidence10` folder.

### Reproducing the two changes

1. Open a copy of `TR3-library.openscreen`, SHA-256
   `00c1bc7de3802c3ac272f745179c928536fd91962a3ab7e3c98f1bcb861475cf`.
   The fixture has an old unscoped 1–2 s trim on B and a 4.6–6.0 s trim on E.
   Open Media. Drag B's card onto the clip lane. Save, scroll down in the transcript,
   undo, then use the plus on the same card. The previous Mac cards had no add
   action. The correction calls the shared clip appender. Import one file with sound
   and one silent video to check stream metadata.
2. Open `TR3-legacy16.openscreen`, SHA-256
   `68f290d1226c209e4cac3751426c59504bc0b1b9686a1dc3bd7d56153dba7650`.
   The version-2 envelope points at the ten-second clip A. Set `speedRegions` to
   16× over the first eight seconds. Select Speed and export MP4 in 720p at 30 fps.
   The duration should be 8/16 + 2 = 2.5 seconds. Repeat with a native five-clip
   project `TR3-speed16.openscreen`, SHA-256
   `4c26b8c30ffb891e99100a45aab11fdb86b98671772bb201db19d87f41bc95e2`.
   The expected duration is 34.5 seconds.
3. M415–427 exercised both changes before packaging on a local executable with SHA-256
   `f136e0da9def06b592a600ec68e707698e01c20d9166b65e4449e566af1553f0`.
   M428–439 ran the installed 2.5.0 app in a separate profile on the identical old
   envelope. Its speed inspector showed 16×, the speed pill showed 0.5 s, and the
   transport retained the raw duration of 10 s. The exported video and AAC each
   lasted 2.5 s. The original project file remained byte-identical.

### Package results

| Artifact | SHA-256 |
|---|---|
| OpenScreen-macOS-native.dmg | `e7d27de869877fe934920eba4c3d9d6de6634ec37b35f9cc264e643261c60b50` |
| OpenScreenApp | `07dc3fd75ece42b5fb982731007e2ba5526b4d8d7b2fe434aa0303961856e303` |
| openscreen-cli | `d0a472b31efd521acf90b00e0bd9e4568961c34b7ad06965f2683395268fa279` |
| openscreen-mcp | `00bf91b58c635d51f01396ef1b79e8e8c1cf919057f728209d090442daa78408` |
| mcp-insert-export.mp4 | `a30a0a419a22a9ee4e63c599332fb1398d5f98afd91353bfed192738167ae356` |
| mcp-whisper.srt | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| TR3_rc19_Legacy16.mp4 | `42b215b8953a4cf385097345f31bcf255d5b77b615322737a7dac626898df748` |
| TR3_rc19_Speed16.mp4 | `6d1c7d7bdfc67a70608238146947ce505b0131fe17e1d319253dad573bdda6ba` |
| TR3_v25_Legacy16.mp4 | `94c0c6ffefd0ec2ea0f06779c26785ef4d64b4003f7d40e71278bb02d08d69fd` |

- On the 49,343,531-byte verified DMG, 36 app, 10 bridge, 52 core and 62 audio
  tests passed. Both extracted entry points ran 13/13 MCP cases in 20.06 s.
  A separate 16× test exported the migrated, canonical-only and legacy-only projects
  via CLI and MCP. All six 320 × 180 files had 72 frames at 24 fps and 3.008 s of
  decoded audio. The four colour runs and tones matched the source order.
- M440–443 opened the unmodified V2 copy. Playback stopped at 2.5/2.5. Both this
  and the 2.5.0 export had 75 H.264 frames at 30 fps and 2.500 s of AAC.
  The decoded 48 kHz stereo PCM was identical, SHA-256
  `248d6d13d1293eff747fe517756ea114e098c54788b9f9375d8bd2ee83072c97`.
  FFmpeg SSIM across all frames was 0.988295.
- M444–448 displayed 16×, accepted 12,346 as 12.35×, rejected 16,001 and accepted
  16 again. Both streams lasted 34.500 s. The progress label used the raw 1,260
  frames while rendering 1,035. The next revision corrects the shared export plan.
- M450–456 dragged A back onto the montage with and without a cut on A's tail.
  Saved and reopened projects retained the six original word IDs in order on A, D
  and the new clip. Their raw starts were 0, 26 and 42. A's cut from 8.6 to 10
  stayed on A. Replacing the first letter of “one” on the new clip preserved both
  earlier lowercase words. The resulting saved project had SHA-256
  `3205a8a6d4b951d9b2536805844f5501e25a2881532320a760ec0a330ac2c00c`.
- M458–463 used the plus for B. After the two trims, its raw 42–48 appeared at
  39.6–45.6 with all six words. B's first occurrence kept the old 1 s cut.
  Importing the speech clip yielded MPEG-4, 320 × 240, 25 fps, 9.39 s, mono AAC
  at 16 kHz. C imported as H.264, 640 × 360, 24 fps, 10 s without audio.
  The transcript offered transcription on the speech import only. With the new C
  selected, local Whisper added 22 references to that speech clip alone.
  The packaged MCP read all 22 words back after saving.

## Eleventh release check

The exact tested source was `release/v3.0.0` revision
`43624a262c84ea53df31960fc2587079fddc111b`. The source archive SHA-256 was
`299b9bf6ff74f80a986504d62188f9aa98dc7f3f3de5b24296c5a71318ef809f`.
Both build host and test host verified the archive's embedded commit. Only
`crates/openscreen-core/src/export.rs` changed since the preceding check.
This Mac test run was locally named `rc20` for `3.0.0-rc.1`.
The verified DMG, checksums and revision live in `mac-pass11` on the test host.
Synthetic exports, decoded measurements and logs are separate in `mac-evidence11`.


| Artifact | SHA-256 |
|---|---|
| OpenScreen-macOS-native.dmg | `ac57ba95d3870952c77ddd9b72525bcdafd333fe2a1f4efff32c64c4f241d709` |
| OpenScreenApp | `71b74e8f255f84757ff7390a8d931de06410dffd9b8676d1829c4b5a88506d53` |
| openscreen-cli | `d0a472b31efd521acf90b00e0bd9e4568961c34b7ad06965f2683395268fa279` |
| openscreen-mcp | `00bf91b58c635d51f01396ef1b79e8e8c1cf919057f728209d090442daa78408` |
| mcp-insert-export.mp4 | `d27400aaf8e088cf0e80f2aca7a5ea4d74a4f9e4ec8cb5e867676b94bd5cbebb` |
| mcp-whisper.srt | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| TR3_rc20_Cache.mp4 | `cbace200553c1d79bf6fa99ad9b9f46739a0b7c1e1ce5923f59657a5bf35cdcc` |
| TR3_rc20_CamOff.mp4 | `a3da1790de6c092d81e257b144707d7831694a4cf7b94f67cfcfc41486b096b8` |
| TR3_rc20_Cut.mp4 | `0e1f43db3041b233b77e7e3ebe4039a05c6e6122000f5da82cac848cf69243fc` |
| TR3_rc20_D.mp4 | `0532ff10970758122cf6b822e739c37c393e482b878581957227135f0b8ee265` |
| TR3_rc20_D_Restored.mp4 | `54a8720d7c62a55a8f1b5b509b45d96001e2630b82bc52d12bb7f183c1c5a936` |
| TR3_rc20_E.mp4 | `f0d4ec1aac59c0b2095c16a71c2af3d99bd832e222dc8fdb1f19e71907e188c0` |
| TR3_rc20_E_Back.mp4 | `ee2776130c96a11a5459aebe6a37fc4b9d74ee9bb7c004d1d27192eca00cc661` |
| TR3_rc20_FullE.mp4 | `0fa31089753406be7ea8c8a7876251e0b4ff87a5818d971a7e6c6db3ec8e8bd0` |
| TR3_rc20_FullE_Back.mp4 | `f0fc8524eee817e3184ee759ee99d6dc6046bbb2512f11f64d8435650f9c4b95` |
| TR3_rc20_Legacy16.mp4 | `8c8e72d1610b1a4471487d6a78da3cc17dd092f4a1e6f7adb4c488cab012acc0` |
| TR3_rc20_Speed16.mp4 | `0f00c03af3fdfc2706893bd1948fe302d63178d0aafb0e27a1cd1068ae179a2b` |

The 49,343,153-byte disk image passed `hdiutil verify`. We mounted it read-only,
copied the app with `ditto` and checked the extracted copy against the original.
The deep signature check passed for this ad hoc arm64 build. Both the app and CLI
reported `3.0.0-rc.1`. Signing with a Developer ID and notarization remain unverified.

- `rc20-checks.txt` records 36 app, 10 bridge and 52 core tests passing, plus 62
  selected audio tests. With `OPENSCREEN_MCP_BIN_DIR` pointing to the extracted
  app, all 13 stdio cases passed in 17.49 s, including offline Whisper.
  The MCP export had 110 frames at 25 fps (4.4 s).
- `16x/rc20-speed16.log` records all six combinations of CLI or MCP and migrated,
  canonical-only or legacy-only projects. Each 320 × 180 file had 72 frames at
  24 fps and 3.008 s of decoded audio. The frames showed blue for 24 frames, red
  for 12, green for 12 and yellow for 24. The four measured tones were 330, 440,
  550 and 660 Hz in that order.
- M465–466 repeated the 42 s project with 16× over its first 8 s. The progress
  indicator showed 120 and 696 of 1,035 frames. The MP4 had all 1,035 frames at
  30 fps. Both H.264 and AAC lasted 34.500 s. This closes the previous progress
  regression. M468–469 repeated the original 2.5.0 project. The display, duration,
  75 frames and decoded PCM matched the previous test. `rc20-v25-match.txt`
  records identical PCM to the 2.5.0 export and full-frame SSIM 0.988295.
- M471–475 selected “one two three” on D and pressed Backspace. The erased
  project had SHA-256
  `57e2f36a42d69893c9bc31568bc36b032407f9520ad4b0c1f043a18c433187ae`.
  Both exports had 1,512 frames and lasted 50.400 s. The erased version had
  zero-valued samples from 27.86 to 29.04, including both word boundaries. A
  retained −14.67 dBFS and the next phrase on D retained −17.99 dBFS. The camera
  stayed visible. After restoring the three markers the caption reappeared at
  frames 834 through 872 and disappeared at 873. The complete decoded PCM matched
  the original recording. `rc20-media.json` contains the test windows and hashes.
- M476–478 retried Overtype recording and both capture tabs. The app displayed
  the microphone permission error and an explicit macOS capture denial. Refresh
  returned no windows or displays. No permissions were changed.
- M481–485 cut the last 1.4 s of E. Playback and MP4 both ended at 40.6 s
  (1,218 frames), then 42 s (1,260) after clicking the red margin marker.
  M487–489 removed E entirely with a 2× speed region at 1–3 s. Playback and MP4
  ended at 35 s (1,050 frames) and returned to 41 s (1,230) after restoration.
- M490–496 required both items to be cached before confirming generation. The
  0.4 s hold carried “Bienvenue”, blue camera and tone. The caption and camera
  were gone at frame 12. A 1 s pause cut removed 30 frames, reducing 132 to 102.
  At frame 71 the scaled RGB image still matched the original. Frame 72 had mean
  absolute error 0.25 against the original at frame 102 and 12.12 against the
  original at 72. Restoring the pause, removing the camera and disabling captions
  returned 132 frames with bit-identical decoded audio.
- M498–500 dragged A into the project with a 1.4 s cut on the first instance.
  A, D and the new instance retained six word references apiece. The new clip
  started at 42 s raw and 40.6 s edited. After reopening, replacing the first
  letter with “O” changed “one” to “One” only on the new clip. The saved project
  had SHA-256 `7a78b9d8a10b5c356085c4354191ab6119283e7800e322465962a516e66c450f`.
- M502 typed a sentence on a file without an audio stream. The preflight asked
  for a key plus a voice sample or preset. No provider request was made.
- M504–508 appended B, imported a 9.39 s MPEG-4 video with mono AAC at 16 kHz
  and imported a 10 s H.264 video without audio. Only the speech import offered
  transcription. With the silent clip selected, local Whisper added 22 word
  references to the speech import. MCP read the same words from the saved project.
  Both B occurrences retained six references and the old trim stayed on the first.

The remaining items below still prevent release clearance. The cached camera test
cannot establish how a live avatar looks, and file transcription cannot establish
how the microphone behaves.

## Twelfth release check

The exact tested source was `release/v3.0.0` revision
`aedae1fa309a1628f9233fe8e8a49449a4e399ab`, version `3.0.0-rc.1`.
Windows and macOS both read this revision from the source archive via
`git get-tar-commit-id`. The archive had SHA-256
`e61b4d2e570a3d69ada68eb38bb43b6cbeee39339025ab97f316b1c003849eca`.
The local test identifier is `rc21`. The 49,344,364-byte arm64 DMG in
`mac-pass12` passed verification, a read-only mount, a comparison of the
extracted app against both the image and the build output, and a deep check
of its ad hoc signature. The app and CLI returned the expected version.
The separate `mac-evidence12` folder holds all synthetic media and measurements.

| Artifact | SHA-256 |
|---|---|
| OpenScreen-macOS-native.dmg | `0ab00b18ca9e180d01f3e8db3aafb105d730e0072f7a6a009c8235e27ae48d5c` |
| OpenScreenApp | `782e662cccd057f1f2397a46c2eff98a1c9ba036428c51d65bef9dd1ed3eb902` |
| openscreen-cli | `011c5721e7adebb384f71f3db042ac793e128608a25be0e1b5992f80456e9b6e` |
| openscreen-mcp | `25fbb379facc32d24b5c749fceb3ce54abe20677bf2eabf3a908de5cf1358fc8` |
| mcp-insert-export.mp4 | `83b399e5b4a27009fa2858d5714a69f475079c79e4848e7eedf4705d90c33adb` |
| mcp-whisper.srt | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| TR3_rc21_Cache.mp4 | `d155379ab225bd13a33011c3e40587678284314b9bff17e22b3017dda500c14d` |
| TR3_rc21_CamOff.mp4 | `5da25ac3347379fe1407474358a912d2640e4673b7682e98299f312f9cfe7655` |
| TR3_rc21_Cut.mp4 | `d9a449f93c959170ded28998dca25af05355a590c87a1b43dfc0a5063006ebd9` |
| TR3_rc21_D.mp4 | `66fd63190346b099bd73d26f2cdee8401e9d115c3a62dbf58d3be8f4b3332cfb` |
| TR3_rc21_D_Restored.mp4 | `56c9df483c7f72e81cf8ff1aa731a4df5e675baba75af26f65a8a3244079ea82` |
| TR3_rc21_E.mp4 | `11bfaad0df54d7e64ab079e34eac92936c9a00050b3f999b6e5083cd49790c64` |
| TR3_rc21_E_Back.mp4 | `e1accbc4f6b8897d5996409df85f10b4de223bfae995f73a27ca6b0a26b5cf8d` |
| TR3_rc21_FullE.mp4 | `2409362a44112edbee79df9a8c497123be5e142e56bd4f02f206132904a10850` |
| TR3_rc21_FullE_Back.mp4 | `0bf68877e632bfd0d872141414c325834f17e0f5725cfae2252f83be6ecc9bfa` |
| TR3_rc21_Legacy16.mp4 | `9df969252553aa98d1964d8f87686b477a545b99682246d3cc9d04176cb123cb` |
| TR3_rc21_Speed16.mp4 | `d4d871154534ad12e7d118e21e11d6e1a9010794e42b729b1bdc3e4da00d99a2` |

- The 36 Swift app tests, 10 Swift bridge tests, 53 core tests and 62 selected
  audio tests passed. The core suite included
  `repeat_fill_names_the_exclusions_without_editing_them`. Using the CLI and
  MCP binaries extracted from the DMG, `narration_stdio` passed 13/13 in 19.79 s.
  Its output had 110 frames at 25 fps (4.4 s). The six separate 16× comparisons
  passed again with the same frame counts, colours and tones.
- **TR3-23 on P12 has a feedback issue.** M511–517 opened “One two three.”
  over a 10 s silent clip and explicitly deselected both voice and camera
  for “One”. We clicked both global buttons again in English and, after
  reopening, in French. “One” remained excluded, the other words kept both
  requests, and the saved project was unchanged. Review in French required a
  key and a 10 s recording. Neither button explained the exclusion in either
  language. The shared action set the status correctly but the Mac bridge
  returned only the document projection. The Windows cursor patch in this
  revision does not run on macOS.
- M518–520 verified 16× and a progress count out of 1,035. The desktop export
  lasted 34.500 s. The old project ended at 2.5/2.5 and matched the app 2.5.0
  baseline with 75 frames, identical PCM and SSIM 0.988295.
- M521–525 selected and erased the same three words on D. The saved project had
  a single continuous mute from 27.8 to 29.1 and no trim. Both MP4 files had
  1,512 frames at 30 fps. Every decoded sample from 27.86 through 29.04 was zero
  before restoration. Using the three markers restored the original PCM.
- M526–529 again encountered macOS microphone and screen capture denials. Both
  the display and window lists remained empty after refresh.
- M530–537 applied two cached outputs to H, cut a 1 s pause, restored it, and
  removed camera and captions. The exported video changed from 132 to 102
  frames and back to 132 with the original sound. The blue camera and title
  ended at the boundary between frames 11 and 12.
- M538–548 repeated the partial and complete terminal cuts of E with and without
  the upstream speed region. Playback and MP4 matched at 40.6 s and 35 s.
  Clicking the red markers restored 42 s and 41 s respectively.
- M549–557 dragged A to the timeline, saved, reopened and changed “one” to “One”
  on the new occurrence. A and D kept “one” and their six source references.
  Only A had its original 1.4 s tail cut. Adding B by its plus, then importing
  speech and silent files kept both tracks' metadata. Whisper transcribed
  exactly 22 words on clip 7 while clip 8 was selected. The packaged MCP read
  the same words.
- `rc21-vs-rc20.json` compares SHA-256 of decoded video from P12 and P11.
  All 11 desktop exports and the MCP export matched frame for frame. All
  11 desktop exports also matched their previous decoded 48 kHz stereo PCM.
  The signing and permission limits above still apply.

## Thirteenth release check

The feedback defect in P12 was fixed in
`38568a874d31ca5278c2873288dc54bd011a6dc2`. The bridge now returns the
existing status from the shared edit command, and Swift shows it above the
buttons. M560–567 were preliminary development checks, including a repeated
click and one-step undo. The release checks below used the separate P13
package from `5c1f76f5c9274ac6bf92e4f1c737b0a5256a0bec`, local name
`rc22`. Its Git archive SHA-256 was
`7fa8393d859d2f00c089d0d4a451defc32dd5b5caf804acbc090bd6db082c503`.
The 49,336,780-byte DMG passed verification, read-only extraction, comparison
with the build and ad hoc signature checks. The host retained the image in
`mac-pass13` and the test media and logs in `mac-evidence13`.

| Artifact | SHA-256 |
|---|---|
| OpenScreen-macOS-native.dmg | `6b36022aaabafc32c0751f58f5685cb1b5883ff61dd756a481d56bd73323b2f6` |
| OpenScreenApp | `3a6fa3374ec196f770eecbe48d4a7c842ff89ec81c93966a9dd8a3c4f12d0b3b` |
| openscreen-cli | `011c5721e7adebb384f71f3db042ac793e128608a25be0e1b5992f80456e9b6e` |
| openscreen-mcp | `25fbb379facc32d24b5c749fceb3ce54abe20677bf2eabf3a908de5cf1358fc8` |
| mcp-insert-export.mp4 | `4ef327a31c56ec81c76f736d141617c232a068291da71ffd77030cac652cd9b2` |
| mcp-whisper.srt | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| TR3_rc22_Cache.mp4 | `c6ac232ea32c2e7ff9b9c51794205e8839e1a4ed96d9abe2a29c0964565e8ace` |
| TR3_rc22_CamOff.mp4 | `97b632ca9ad40c430d7210a0412a5562475f3ae89cce4cfe0855480c6f198ae8` |
| TR3_rc22_Cut.mp4 | `9045c3f3752f9006ff6aca6fcb2f61bb61b44b6e15335d7478f196663ff97733` |
| TR3_rc22_D.mp4 | `9bc6f173484fb5d3521581184f57fc64423666d5986b6333b03fc4d00dd5af76` |
| TR3_rc22_D_Restored.mp4 | `c34a96a5cbd1fcd09420b5a77a34ae5bd24e69c32bf494c1223b315f79421845` |
| TR3_rc22_E.mp4 | `f17e37129334e62dfd8d49d893ee475ec8c5e5b6ab4039eca65eb0dfd81f5742` |
| TR3_rc22_E_Back.mp4 | `0c5f2238b7ff2590119f3bae6ed5896aead06c4102ca4fc85e32d45adc02ddb3` |
| TR3_rc22_FullE.mp4 | `ac2a5d6f7ade6e0a22c6287ea0532f19f1e006d5eabc2782e35abcd371fc300a` |
| TR3_rc22_FullE_Back.mp4 | `5aad9e5628713a0b3cffb0c4eab400f9781558dc1e4c2994c8c5ee9591a74a77` |
| TR3_rc22_Legacy16.mp4 | `c9559c20e52315d65f158faf043c58b79d2d411c4008a4d887f2b5b8b38bcf6e` |
| TR3_rc22_Rate24.mp4 | `6307261e3d7c00b5733290dd7a168587712f54a9c5833f50b8d19d2169c4a38b` |
| TR3_rc22_Speed16.mp4 | `f2532ca7d5f477ac1a468359dd808effc96c5ba8719e3d9e7298385a9640a7c3` |
| TR3_rc22_Trim24.mp4 | `02c0823376ad5925256378058355337048bf024a152cf9fa00ecdb921a87381f` |
| TR3_rc22_Trim24c.mp4 | `5603926fc61e3809719623052e09b80acdde6079ded161148d30ea9fd061367d` |

- 37 Swift app tests, 10 bridge tests, 53 core tests and 62 selected audio
  tests passed. The app suite includes
  `testRepeatedFillReportsExclusionsInTheActiveLocaleWithoutChangingTheProject`.
  The extracted binaries passed `narration_stdio` 13/13 in 6.97 s. All six
  independent 16× CLI and MCP checks returned 72 frames in 3 s.
- M568–580 used the typed sentence from P12. We added camera, excluded
  both media on “One” and tried both global actions again. The two requests
  remained active on “two three.” We excluded those words as well and
  repeated the actions in English, then French. In both languages the messages
  explained the exclusions. MCP reported an empty plan, zero voice requests
  and zero camera requests. Before and after hashes of the fully excluded
  project in both locales matched
  `3886d0743f6116a265d5c96a13a836cc770225bd0ba2e58886027eef69564ec1`.
  A clip with no words prompted the user to type or transcribe. A clip with
  both recorded tracks reported that the passages already had the media.
- M582–584c used the same 18 s, 16× test project as the headless checks in
  the desktop app. At 24 fps the counter read 6/72. A 0.5 s terminal cut
  changed the expected length to 60 frames. We captured 42/60 and 60/60 on
  the 1080p repeat. The 720p files decoded to 72 and 60 frames. The 1080p
  repeat also decoded to 60. The last yellow region changed from 24 to 12
  frames. All four tone frequencies stayed correct.
- M586–589f erased a fresh selection from 27.8 to 29.1 on D. All decoded
  samples from 27.86 to 29.04 were zero. Clicking the three restore markers
  brought the original soundtrack back. The two exports contained 1,512
  frames each. The app again reported that macOS denied the microphone,
  screen and window capture.
- M590–597 applied the two cached layers, enabled captions, cut 1 s from the
  silent footage, restored it, and removed the camera and captions. The MP4
  length moved from 132 to 102 and back to 132 frames.
- M598–607 played through the end after partial and full tail cuts. The
  clocks matched the exported durations of 40.6 s and 35 s. Restoring those
  cuts increased them to 42 s and 41 s.
- M608–612 verified the 1,035-frame counter and the 2.5.0 speed project.
  The latter matched 75 frames and identical decoded sound. SSIM was 0.988295.
  The 11 desktop PCM hashes matched P12. The video comparison found 10 matches
  out of 12 including the MCP output. The two differences, Cache and Cut,
  used white Inter 48 captions in this run and yellow Oswald 60 in P12.
  The no-caption file was identical after decoding. The P14 check below
  repeats the comparison with the P12 caption preset.

## Fourteenth release check

The final Mac test used `release/v3.0.0` revision
`79b926b654b38b2d0efad0e6740ecafb003d6302`, version `3.0.0-rc.1`,
local name `rc23`. Only the Windows compositor source changed after P13.
The archive had the expected commit ID on both machines and SHA-256
`b2969865504ce8ebf96a3a43d8995fd6b91e87144b3a4197e92321aaf4995941`.
The arm64 disk image contained 49,336,782 bytes. Verification included
`hdiutil verify`, read-only mount, `ditto` extraction and recursive comparison
against the mounted and built applications. The app passed deep signature
verification with an ad hoc signature. The GUI, CLI and MCP checks used the
extracted binaries. The image and hashes are in `mac-pass14`. Synthetic
outputs and measurements are in `mac-evidence14`.

| Artifact | SHA-256 |
|---|---|
| OpenScreen-macOS-native.dmg | `49ebccf5254234d1371b93a904848a806cdaf118ddc5af4a87a090136504fd3d` |
| OpenScreenApp | `835e1406d2b632dd7f728fdd46c1d42ebf03c69045111a8f6d132dfaaafeb8f5` |
| openscreen-cli | `011c5721e7adebb384f71f3db042ac793e128608a25be0e1b5992f80456e9b6e` |
| openscreen-mcp | `25fbb379facc32d24b5c749fceb3ce54abe20677bf2eabf3a908de5cf1358fc8` |
| mcp-insert-export.mp4 | `487d3b71753164ed6a0632a9137ba9ec3011a69c06d02cf5913fd78ac6a2266b` |
| mcp-whisper.srt | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| TR3_rc23_Cache.mp4 | `24dabedbc73f1b66f49c4a490a1bf35a8da229d02cb10906043dd5e17787550b` |
| TR3_rc23_CamOff.mp4 | `c898b4403e78bbca38047c5ca521d616d756b2e32caba343a41e2a8e384fb36a` |
| TR3_rc23_Cut.mp4 | `dbf262c267ba2ca9f6dad53e560bb71b709bf0b3bd1e80bd6c9d1810990d700c` |
| TR3_rc23_D.mp4 | `11fc2bcf954566479f7b0951b8565a8589958d80ec7a4e794bab0b1123efd25f` |
| TR3_rc23_D_Restored.mp4 | `a29a0831ab42876687b9fcd4af4f966a379724a19277dbdc485aefe4747a5d9d` |
| TR3_rc23_E.mp4 | `d6f367b976aa2b4bbd12a383554b053fe1afa8713168c23131df02eb9fb281b4` |
| TR3_rc23_E_Back.mp4 | `30974dee4704ce0e340a66e8c31764b9d6f30b9bb281a0e7b5e08a609c8af078` |
| TR3_rc23_FullE.mp4 | `83e63ca2e96c68bdc25a97282c11e8a1ac0d1a14736de845978b7f6a8cb46d68` |
| TR3_rc23_FullE_Back.mp4 | `6ebf7a2d86ef6ab2d6cade64c888f008a248f2e9346c668df6644ffde85b792a` |
| TR3_rc23_Legacy16.mp4 | `fc200289149d49d054b4283ca09e61fc2e922c7b515e429e0407ceba84e496a4` |
| TR3_rc23_Rate24.mp4 | `7a58087f01ee641c2ac653df39c7934aeff979f43a6f56caaf7db951a5868268` |
| TR3_rc23_Speed16.mp4 | `f66db6b9467aa884158f2c015665a9868097e0147fb65ad6a3b593c0b4c2103b` |
| TR3_rc23_Trim24.mp4 | `78e80744fab6b70e205d81696679026c71463b83e46c1e6f4f5a645f9960f12f` |

- The 37 Swift app tests, 10 bridge tests, 53 core tests and 62 selected
  audio tests passed. The CLI and MCP passed `narration_stdio` 13/13 in 7.57 s,
  including local Whisper. The inserted output had 110 frames at 25 fps.
  The six 16× variants returned 72 frames in 3 s. The colour sequence lasted
  24 blue, 12 red, 12 green and 24 yellow frames. We measured the expected
  330, 440, 550 and 660 Hz tones.
- M613–621 and M627 retested the project with typed speech, partial exclusion,
  full exclusion, a blank script and an existing filmed passage. After full
  exclusion the English and French buttons both explained what was skipped.
  We verified zero voice and camera jobs through the packaged MCP in each case.
  The excluded project's SHA-256 remained
  `77630d9562d20a11f4258cc8c3138f088b8825c3d35ad07390e122024bf005d4`
  before and after the buttons in both locales.
- M622–625 clicked the microphone at 5.0 s in C with Overtype selected.
  The French microphone error appeared. The French recording action fit
  inside its button. Some source controls and the chooser remained in English.
  macOS denied display and window capture again. Refresh still returned zero
  sources. No permission settings changed.
- M629–632 showed export progress of 24/72 at 1080p24 before a 0.5 s
  terminal cut and 24/60 after it. The MP4 files contained 72 and 60 frames
  over 3.0 and 2.5 seconds. Only the last yellow section lost 12 frames.
  All four tones survived.
- M633–638 erased a fresh selection of three words on D from 27.8 to 29.1.
  The decoded peak across 27.86–29.04 was zero. Clicking all three restore
  markers restored speech and the original decoded sound. Each output had
  1,512 frames over 50.4 s. The duplicate on A retained its audio.
- M639–647 repeated the partial and full tail cuts of E with and without
  an earlier speed region. Playback clocks and MP4 durations agreed at
  40.6 s and 35 s. Restoring those cuts yielded 42 s and 41 s respectively.
- M649–656 applied the cached camera and voice, enabled the Bold caption
  preset and cut 1 s from the dotted silence. The output changed from 132 to
  102 frames. Restoring the cut and disabling the camera and captions brought
  the output back to 132 frames with the same decoded sound.
- M657–661 checked the 1,035-frame counter over 34.5 s and the separate
  legacy 16× project. The latter matched 2.5.0 at 75 frames in 2.5 s with
  identical decoded sound and video SSIM of 0.988295. The comparison in
  `rc23-vs-rc21.json` found 12/12 identical decoded videos including MCP,
  and 11/11 identical desktop PCM streams compared with P12.
- **Open in this image.** M650b–650c and M662–665 isolated a click target
  problem in the caption style grid. Clicking inside the right edge of the
  French “Gras” tile left “Classique” active and saved white Inter 48. A click
  on the word “Gras” activated the tile and saved yellow Oswald 60. We used
  the latter saved preset when comparing the P14 and P12 exports.

## Remaining desktop checklist

| Area | Result and scope |
|---|---|
| Launch, HUD, permissions and selection | Partial. Native packaged editor and recording mode launched. M104–121, M321–323, M387–389, M477–478, M527–528, M589c–589e and M624–625 showed no available screen/window list and an explicit capture denial. M163–166 show 2.5.0 onboarding and entry via its HUD. No system approval or permission resets were attempted. |
| Capture, automatic zooms and real webcam | Blocked by capture approval and missing physical camera. No recorded takes, device quality, countdown, tray stop, capture folder, low-space or recording shutdown claims. |
| Editor, project load and media | Partial. Launch with a project, editable clips, scroll through a long media grid, title, mode buttons and resizing were checked. Missing-file recovery and other third-party formats were not covered. |
| Transport and preview | Partial. Checked seek, play, pause, active clip changes, held pictures, camera presence and captions. No prolonged audio drift or high-DPI performance run. |
| Timeline and clips | Partial. Checked trims, drag over a boundary, reordering, duplication, deletion, undo and redo. Full pan, zoom, snap and multi-select matrix remains. |
| Regions and anchored modifiers | Partial. Trim grouping and separation were exercised. No equivalent complete pass for speed, zoom, annotations, blur, effects, full camera or all modifiers under trims. |
| Independent music and effects | Partial. WAV import, gain adjustment, mute and both exports passed (M253–259). No separate effects lifecycle or cut-crossing automation run. |
| Transcript, local speech and captions | See the 32 rows above. Native V3 replaces the historical Electron word, voice-over and Avatar Studio checklists. Language glossary, custom caption placement and translation were not run. |
| Chat, providers and AI camera backgrounds | Skipped. No approved live provider or upload. No account or API key changes. |
| MCP | Partial. Both local stdio entry points passed the headless checks above. No authenticated HTTP or external client run. |
| Compositor, export and speed audio | Partial. MP4 files were decoded independently. GIF and the 1.5× case passed (M243–251). Long-run cancellation and the complete speed-region matrix remain. |
| Settings, keyboard, themes, accessibility and i18n | Partial. English, French, media search, tab fit, camera/microphone selection, local model and common keyboard actions checked. No full theme, keyboard remapping, screen reader or locale matrix. |
| App menu, About and updates | Partial. Open and Save via menu and shortcut. Update installation, downgrade, release links and stable channel were outside the isolated candidate test. |
| Editor dialogs and persistence | Partial. Reopened saved projects and checked word, trim, insertion and camera ownership. No destructive recording management. Window bounds on a second monitor untested. |
| macOS platform checks | Partial. App, CLI, MCP, FFmpeg and local STT tools bundled. Metal playback and H.264 output exercised on M1. The host had developer tools. No clean-machine, Retina, older macOS, OS picker approval, Spaces capture, notes exclusion, physical PiP, QuickTime or notarization run. |
| Windows and Linux platform checks | Separate machine reports. Nothing on those desktops is counted here. |

The [final package checks](#fourteenth-release-check) supplement the desktop evidence.
The permission-blocked and unexecuted scenarios remain open.

## Follow-up outside the release image

On the same Mac, we applied six Swift file changes to a separate copy of the
P14 source and linked the unchanged P14 Rust library. The patch in
`mac-controls-dev/controls.patch` has SHA-256
`36ec25998048007596b9dc6525a821a5884fe90e1f3d50999490b5d6caf2c702`.
The development `OpenScreenApp` had SHA-256
`ea923c895e6d21be5c45b43fc123bb1ff280a1a290a4e7802bd9b5ac0e5fea8c`.
All 38 app tests passed, including
`testRecordingControlsFollowTheChosenLocale`.

- M666–667 and M675–676 showed the recording page and source chooser in
  French and English. Controls fit and the folder button showed the actual
  folder name. The system’s capture refusal still used the OS language.
  Permissions stayed unchanged.
- M668–673d and M677–682 repeated 13 clicks in the four caption style tiles.
  We clicked on the labels and inside the tile edges, saved the project
  after each click and compared the caption settings. All 13 selected the
  expected preset. The failed M663 position selected Oswald 60 in French
  with captions initially disabled and enabled, and in English. A click at
  the opposite edge returned to Inter 48. The other tiles saved light
  background Inter 48 and normal weight Inter 40. The evidence file
  `mac-controls-dev/mac24hits.jsonl` has SHA-256
  `04a6a4e2b6ccb2207a2d5a08532e5759a88ad7376ab525e9a1e111a522354dd8`.
- We verified the P14 disk image hash again on the Mac and the host after
  the development tests. The fixes above remain outside that image.

## Integration package at 0037f412

This check used the ARM64 image from [Actions run 50223857556](https://github.com/getopenscreen/openscreen/actions/runs/50223857556)
on `codex/rc3-native-integration` at commit
`0037f41230a6a0b98ccff2431dd6de2d95f7f85e`.
It runs separately from the frozen rc.1 image. The artifact and run both
identified this commit. We downloaded artifact `17194664471` with
`gh run download`, checked its ZIP against the GitHub digest and verified the
49,112,278-byte DMG against the supplied checksum on both machines. The Mac
verified the disk image, mounted it read-only and compared the extracted app
recursively with the mounted copy. Deep verification of the ad hoc signature
passed. The evidence folder is `mac-integration-0037` on the test host.

| Artifact | SHA-256 |
|---|---|
| Actions ZIP | `309c00f59021c3d0bccd86868932be46276fa2230e01b080157ffb81c02dd722` |
| OpenScreen-macOS-native.dmg | `c4862ec1876a890c09fc12500a7e16cd76ab73ac1bfbef588a4cf19ae71c1223` |
| OpenScreenApp | `59d0dfeeff8ec65f57e4fdab168837c5f83cf3b574b072b61f804e0ec12b8009` |
| openscreen-cli | `72da53fbf00ecf1234e0056f66d29814e135a26280df64a9e44c0d5ef0878109` |
| openscreen-mcp | `621bd212dd185f00df8b2ce429d86175895d121ca8c10064419d8a36499c40d3` |
| mcp-insert-export.mp4 | `a16ce72162ea4577e1deeae798dda00a2e448621d4f7aa62142146f8fbaac168` |
| mcp-whisper.srt | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |

- With `OPENSCREEN_MCP_BIN_DIR` pointing to the extracted app, all 14
  `narration_stdio` tests passed in 18.58 s. MCP-14 kept a space and newline
  anchored after saving and reopening. Bulk voice and camera actions kept
  the queue empty. Replacing the whitespace with “Hello” requested voice.
  Local Whisper returned 22 words and four subtitle cues. No paid calls ran.
- After the 10-frame insertion, we compared all 100 moving frames of the
  25 fps export with the test pattern. We measured the mean absolute luma
  difference in a central 160 × 120 crop against the expected source frame
  and up to two neighbours in each direction. All 100 matched the expected
  frame most closely. In P14, 15 matched the previous frame instead. The
  15 indices matched the rounding errors in `(n - 10) × (1 / 25) > n / 25 - 0.4`.
  Nine near-repetitions in P14 fell below a 0.5 luma difference between
  consecutive moving frames. None did in this build. The scripts and
  per-frame data are in `ci0037-checks`.
- M684–685, M691–693 and M711–712 verified the recording page and picker
  in French and English. The app showed a French microphone permission error.
  Screen and window capture remained denied after a refresh. macOS supplied
  the denial text in the OS language. No permissions changed.
- M687–688 showed “About OpenScreen 3.0.0-rc.1” and “Version 3.0.0-rc.1 (1)”.
  The version matches the bundle. The app menu remained in English with
  French selected.
- M701–718 verified 12 caption style clicks on text and inside the edges
  in French and English. All saved projects had the expected style. M703
  used the exact position that failed in M663 and saved yellow Oswald 60.
- **Open in this package.** M694–699 reproduced a separate problem on the
  top bar. Clicking just inside either edge of the inactive Record tab left
  Edit selected. Clicking the centre opened Record. The right edge of Edit
  also failed until we clicked its label.

## Local top bar retest after 0037f412

We built the `0037f412` source locally with the toolbar and test changes
later committed as `81a4c470a966111b92315eba98c6982a2dc5f0c7`. This build
excluded the separate version change in `AppCoreModels.swift`. The local
app executable had SHA-256
`65b9de07bfb3131647586766bce8436d9ae38c7b83300eea8706949bb27fa642`.
The original Actions and P14 images retained their recorded hashes.

- The new `EditorTopBarTests.testModeTabsAcceptClicksInsideTheirPadding`
  sent clicks to a test window 6 pt inside the tab edges. Before the fix,
  the centre checks passed and all three edge checks failed. All 39 app
  tests passed after the fix. The targeted test also passed three repeated
  runs. The logs are in `mac-topbar-dev`.
- On the desktop, M719–726 and M736–741 clicked both inside edges of each
  of the three tabs in French and English. All 12 clicks selected the
  intended view, including the positions that failed in M695, M696 and
  M698.
- M727–734 used the application menu, enabled the Bold caption preset,
  clicked Undo and Redo near their edges, opened Presets, opened and closed
  Export and toggled the chat panel. Undo disabled captions and Redo
  restored Bold. We sent no chat message and started no export.

## Integration package at 81a4c470

The [native Mac job](https://github.com/getopenscreen/openscreen/actions/runs/50227268251)
built `81a4c470a966111b92315eba98c6982a2dc5f0c7`. These integration results
are separate from the P14 release candidate. We downloaded artifact
`17196218544`, checked its ZIP digest against Actions and verified the DMG
on both hosts. DMG SHA-256 was
`47368af1feb7a0378b794e40c586d0aa7188d1e4210007249fa3721b59943a25`.
The read-only image verified and the extracted arm64 app passed strict
signature verification with an ad hoc signature. The original P14 image
retained its recorded hash.

- M744–745 showed `3.0.0-rc.1` in the app menu and `3.0.0-rc.1 (1)` in
  About. The app executable, CLI, MCP server and CLI-hosted MCP reported
  `3.0.0-rc.1`. The app's `os_app_version` symbol also returned that
  literal. The menu entries remained in English in the French session.
- The matching Rust harness ran against both extracted executables via
  `OPENSCREEN_MCP_BIN_DIR`. All 14 stdio tests passed in 7.79 s, including
  local Whisper. The insertion export had 110 frames at 25 fps, 4.4 s.
- M746–761 clicked the left and right inner edges of each of the three
  tabs in French and English. All 12 clicks selected the expected view.
  M743 and M747 still showed denied microphone and screen capture access.
  The source picker listed zero displays and windows. We left macOS
  permissions unchanged and skipped live capture and paid generation.
- M762–773 used copies of a 22-word local Whisper fixture with a deliberate
  transcription error. We enabled Bold captions, exported the baseline,
  selected the letter “a” in “screan” and typed “e” in Overtype mode.
  The saved word “screen” kept its 0.70–1.08 s interval. The review
  scheduled no voice or camera work. We exported again, turned captions
  off and exported a third time. Both corrected SRT files were identical.
  Local OCR at 1.30 s read “screan”, “screen” and no text respectively.
  The later cue at 3.70 s matched on the first two exports and disappeared
  on the third. All three H.264/AAC files had 282 frames at 1280 × 720,
  30 fps, 9.40 s. Decoding the complete audio to 48 kHz stereo s16le gave
  the same 1,806,336 bytes each time, SHA-256
  `b80a39863304447112a6e453ff97f7da4108d0eaa49ece9a1041c2ab367cc9ee`.
  The exports, SRT files, project copies, extracted frames, digests and
  test log are in `mac-integration-81a4/ci81a4-checks`.
- **Failure in this image.** Closing Export with the cross (M766, M769)
  or Cancel (M772–775) closed the entire editor window. Cancel reproduced
  this before rendering and after a completed export. Closing Open project
  with the cross also closed the editor (M776–777). We reopened the saved
  project copies to finish the comparison.

## Local modal retest after 81a4c470

The Mac build used the `81a4c470` source plus the Swift overlay fix and
regression test later committed in `1720b0e4`. Its app SHA-256 was
`b68465554b28efc9acc7301a02e426316a347cbf6a72a7ed5cc1c39f11bd82ac`.
The original DMG above was unchanged.

- The new test clicked the Export cross and Cancel inside a real SwiftUI
  sheet. Before the fix both embedded cases dismissed the parent sheet.
  The two standalone cases worked. After the fix all four cases passed
  in the 40-test Swift suite and three additional runs.
- M778–785 exercised both buttons before and after rendering. The same
  editor window remained open. The 9.40 s MP4s with captions off and on
  still produced the PCM digest above.
- M786–800 closed Open project, loaded a synthetic workspace project,
  closed Settings, loaded another copy via Browse, closed Manage
  recordings, imported an MP4, opened a saved recording and used the
  cross, Cancel and Save in Shortcuts without editing a shortcut.
  M803–808 used the cross, Cancel and Apply in Edit clip. All actions
  kept window 4517 and the editor still accepted input.
- M808–813 exposed a separate preview discrepancy. Applying 180° saved
  the rotation. The exported chart and Metal playback put the counter
  on the left. Pausing moved it back to the right. The source and
  exported frames at 4.5 s are in `mac-modals-dev`.

## Integration package at 1720b0e4

[Actions run 50231532373](https://github.com/getopenscreen/openscreen/actions/runs/50231532373)
built `1720b0e49e1d934641b247f211079aa7c87897f2`. This was a targeted
integration retest after rc.1. The ZIP for artifact `17198328995` matched
its Actions digest. The 48,989,173-byte DMG matched its SHA-256 on both
hosts, `c8fc5ee2e3e5eb53b9015c3ab9af465c1a599cf82a7b88cbb2622fdfd1ccd388`.
The extracted arm64 app passed strict signature verification. The bundle
and CLI reported `3.0.0-rc.1`.

- M838–843 used Cancel and the cross before rendering and after two
  completed exports. All four actions closed only the Export panel.
  M844–852 closed Settings and Open project, loaded a project from
  the list, cancelled Shortcuts, imported a synthetic MP4, opened a
  saved recording and cancelled Edit clip. Window 4676 remained usable
  through all six views.
- The matching Rust harness used `OPENSCREEN_MCP_BIN_DIR` to run both
  shipped executables. All 14 stdio tests passed in 17.37 s, including
  local Whisper and the whitespace case. The headless export had
  110 frames at 25 fps over 4.40 s.
- **Preview failure.** M836–837 used four six-second occurrences of one
  asymmetric chart. The right-hand crop disappeared on clips 2 and 3
  in both pause and playback. The 180° rotation on clips 3 and 4 appeared
  during playback and disappeared on pause. Both MP4 exports showed all
  four intended views at 2, 8, 14 and 20 s.
- M854–858 rechecked the French Transcript and capture picker. macOS
  still denied microphone and screen capture. Refresh returned zero
  displays and windows. We left permissions unchanged. Live recording
  and paid generation remain untested. The Mac session was released.
- Evidence is in `mac-integration-1720/ci1720-checks`, with the two
  chart exports, frame comparison, MCP outputs, logs and screenshots.

## Crop and rotation after 1720b0e4

This local build used the preceding source with six Mac files verified
byte for byte against `977b34d7275da793fb1ea4d7c28d86d32221c197`.
The final local app executable SHA-256 was
`86ca27a2056da86009365b4555665243036347de49285ef11488022c596d643d`.
The shared export renderer and the CI image above were unchanged.

- The Mac bridge passed four targeted Rust tests. All 44 Swift app tests
  and 10 Swift bridge tests passed. The new cases check per-occurrence
  projection, cursor mapping, zoom, undo, the turned crop from the
  v2.5.0 EditClipModal test and preservation of source aspect ratio.
- M820–835 on the first local build checked the four occurrences, a
  half-width crop and a square crop next to a camera overlay. M859–865
  repeated the four occurrences on the final build and checked uncropped
  640 × 480 media. The paused image, Metal playback and export kept the
  same framing and orientation.
- M867–872 reopened the saved 360 × 360 crop. It displayed X = 229 at
  180° and X = 51 at 0° on the 640-pixel source. Reset restored 180°
  and disabled Apply. Dragging left to X = 156 and saving stored source
  X = 124, as required by `640 - 360 - 156`. Duration stayed at 10 s.
- Both CI exports and the final local export had 720 frames at 1280 × 720,
  30 fps, 24 s. FFmpeg returned identical SHA-256 digests for the complete
  decoded video and audio streams across all three files. The chart,
  saved crops, stream digests, screenshots and test results are in
  `mac-crop-dev/modal30-checks`. This local retest did not revisit
  hardware capture or paid services.

## Integration package at e0134194

**Targeted retest passed on 18 December 2026.** The macOS package now
preserves the crop and rotation in pause, playback and export. The editor
stayed open after all six dialogs. The 14 headless scenarios also passed.

[Actions run 50235090807](https://github.com/getopenscreen/openscreen/actions/runs/50235090807)
built `e01341948f7446c668e502f61af61c9f3ff5593b`. The app and CLI report
`3.0.0-rc.1`. This is a separate post-cut integration build. We checked
the ARM64 ZIP against the Actions digest, verified the DMG on both hosts,
mounted it read-only and compared the extracted app with the mounted copy.
Strict signature verification passed with an ad hoc signature. The test
machine was an Apple M1 running macOS 27.0.1 (26A434).

| File | SHA-256 |
| --- | --- |
| Artifact `17199872125` | `2c5bb262d4c7144979a8d8ae48b42be28d019da749b5da4b2cee20fb06589c4b` |
| DMG, 49,131,350 bytes | `7265199ff5e33412ba559c82aaf206cff435a0978c3a56ae6768dfb3b2bbebfc` |
| OpenScreenApp | `05a4a4bbcf6dbecdc329824e040baa2359c52531a06978b2e30b47b62eecb8fb` |
| openscreen-cli | `426071e596b6a14f0acd1742d391b81b1a535a72142b78fe3e9d7f639a39343a` |
| openscreen-mcp | `2e0e3be6ecf6c49fe8f669699b02f91f777ddd62c4a2bf625efb28e928522c9a` |

### Desktop and export

- M873–874 used four six-second occurrences of one asymmetric chart.
  At 2, 8, 14 and 20 s we checked the full picture, the right crop,
  that crop turned 180°, then the full picture turned 180°. Each view
  kept the expected orientation before, during and after playback.
  M897–900 also preserved a half-width crop and uncropped 4:3 video.
- The color check sampled a 79 × 45 grid inside each picture and
  compared it with all four exported views. It found the intended
  framing in 12/12 captures, up from 4/12 on `1720b0e4`. At most 13.2%
  of thresholded channel values differed from the intended view. The
  closest alternative differed by at least 43.9%. This checks geometry,
  allowing for motion and display color conversion.
- M875–880 closed Export with Cancel and the cross before and after
  rendering. M881–889 closed Settings and Open project, loaded a
  fixture, cancelled Shortcuts, imported an MP4, opened a saved
  recording and cancelled Edit clip. Window 4803 stayed usable.
- Both H.264/AAC exports contained 720 frames at 1280 × 720, 30 fps,
  24 s. The complete decoded streams matched each other, the previous
  CI export and the locally fixed build. Video SHA-256 was
  `d67cef6333ad626cb34ae6df88e2efa29cf52cfa27d61220be14003a0d44f90b`
  and audio SHA-256 was
  `78faf24c79f67e270a58892bf89fc26f46f0ed853041d0f604f69fff19d40fa4`.
- M891–895 reopened a 360 × 360 selection on a 640-pixel source.
  It showed X = 229 at 180° and X = 51 at 0°. Reset restored 180°
  and disabled Apply. A drag to X = 156 saved source X = 124, as
  required by the 2.5.0 rule `640 - 360 - 156`. Duration stayed at 10 s.

### Headless and coverage limits

The `narration_stdio` harness from the same commit used
`OPENSCREEN_MCP_BIN_DIR` to target the two extracted binaries.
All 14 tests passed in 7.24 s with zero skips, including local Whisper,
duplicate isolation, camera restore, whitespace handling and cached
media. The insertion export had 110 frames at 25 fps over 4.40 s.

The preceding pass found macOS capture and microphone access denied.
This targeted retest skipped live capture and paid generation. We did
not request permissions, change settings or publish any build. We
released the remote session. Full release qualification remains partial.

The evidence folder `mac-integration-e013` holds the image, metadata,
`preview-check.json`, `compare-frames.py` and `cie013-checks` with the
screenshots, project copies, logs and outputs. From that folder run
`python compare-frames.py cie013-checks/screenshots cie013-checks/matrix32.png M874-ci32 -`
with NumPy and Pillow to repeat the framing check.

## Integration package at db855c31

[Actions run 50241432745](https://github.com/getopenscreen/openscreen/actions/runs/50241432745)
built artifact `17202513947` from `db855c31e2b378cf02a50a62af91f0b00e990e10`. It is separate
from the frozen `rc.1` image and from the local Wave 1 parity build below.

| File | SHA-256 |
| --- | --- |
| CI DMG (`db855c31`) | `a0aef62e3673682242607fe29e48294a7a1566b6c14c0d696598de6b8b2d88e7` |

- `codesign --verify --deep --strict` passed on the extracted `OpenScreen.app`.
- Headless MCP16 stdio + local Whisper passed **16/16 in 18.16 s** (`h264_videotoolbox`).
- `Legacy [120,180)` and `LegacyCut [45,105)` at 30 fps passed with Vision OCR 6/6 exact
  `"Ancienne"`, 997 Hz voiceover at `-15.40 / -15.39 dBFS`, muted 440 Hz screen track at
  `-136.71 / -143.61 dBFS`, and exact SRT/WebVTT timestamps.

## Local Wave 1 parity build at cd0951701

A separate local build on Apple M1 (`macOS 27.0.1`) tested commit `cd0951701` (shared Rust
FFI cursor catalog + macOS visual/functional parity).

| File | SHA-256 |
| --- | --- |
| Local `OpenScreenApp` (`cd0951701`) | `75570f8f38172ee2c8d13b91932692b287c5fbec066dc7c8d16738f342db3416` |

- **Automated checks:** `swift test --package-path native/macos/OpenScreenApp` passed **45/45**
  in 6.00 s (including `testOfficialBrandAssetsCanonicalCursorCatalogAndPersistenceRoundTrip`
  and `testNativeExportRendersDuplicatedFootageWithSoundAndGIF`), `OpenScreenCoreBridge` tests
  passed, and `codesign --verify --deep --strict` passed on the rebuilt `OpenScreen.app`.
- **Visual & real-input desktop verification (Rusuban M1 console, 17+ screens):**
  - Top bar, brand mark & menu bar tray: verified official emerald `openscreen-mark.png` logo,
    Retina `trayTemplate.png` / `@2x` menu bar icon, Dock icon, leading padding clearing macOS
    traffic lights, removal of legacy Windows right padding so `Export` aligns over the right
    rail, inline save dot beside project title, and anchored Wordmark & Presets popovers.
  - Canonical cursors, Metal shader & export parity: verified all 7 canonical Rust cursor
    themes rendered with real PNG sprites in both Dark and Light themes (`Size 3.60x`, `Cursor
    types`, `Auto-hide when inactive`, `Motion blur`, segmented `Click bounce`). Real OS clicks
    selected `prism-glow` and toggled `Auto-hide when inactive`; `Space` started live Metal
    playback showing the real `prism-glow` PNG sprite rendered by `os_cursor_sprite_fragment`;
    `Cmd+S` saved `legacyEditor.cursorTheme = "prism-glow"` and `cursorAutoHide = true`;
    relaunching hydrated both cleanly; packaged `openscreen-cli export` (`h264_videotoolbox`,
    175.45 fps, 300 frames in 1.71 s) rendered the matching `prism-glow` sprite in the MP4.
  - Audio persistence & multi-track engine: real click on `Mute recording` + `Cmd+S` persisted
    `legacyEditor.recordingMuted = true` and hydrated ON after reopen; `LiveAudioEngine` now
    schedules multi-clip `primaryAssetId` and `plan.tracks` voiceover/narration/music tracks.
  - Audited remaining desktop screens: Media, Record, HUD, Chat panel, Composition, Camera
    layout, Audio, Transcript V3, Captions, Export sheet, AI settings, Shortcuts, Edit clip.
- **Skipped:** live ScreenCaptureKit screen recording and microphone capture (OS TCC denied;
  zero TCC bypasses attempted), physical webcam capture, paid cloud generation
  (`allowPaid=false`), and fresh CI artifact qualification for `cd0951701`.

## Integration package at 6c0d19ab (Wave 3 filmed visual verification)

An exhaustive filmed real-input Computer-Use audit on CI build
[50266075771](https://github.com/getopenscreen/openscreen/actions/runs/50266075771) (`d5f3399c9`,
`208.3 s`, `115` inspected PNGs) surfaced 1 P0 (`Dual Frame` / `Vertical Stack` / `Camera Only`
broken in Metal and paused views) and 12 P1 parity defects. Commit `cf7084b9b` resolved all
findings (`swift test` 10 Bridge + 55 App tests passing), and [macOS workflow
50282634697](https://github.com/getopenscreen/openscreen/actions/runs/50282634697) (rerun job
`155127101428`) built the packaged DMG from `6c0d19abaad83efe5de23b84b9aa1a67aaeb944f`. It is
separate from the frozen `rc.1` (`79b926b6`) image.

| File | SHA-256 |
| --- | --- |
| CI DMG (`6c0d19ab`) | `8b21bff156d9441bdcb15cb642f2040c7cccdd51077e451b4471368864a4a7c0` |
| `OpenScreenApp` | `08fbe639adc59625902c93a6e54b0af220e3489e3239e08691a9ec64ce4455c4` |
| `openscreen-cli` | `93f1d7efd776cb0ff9aee4b0ce73c0834fcf6a9f45f44f5a94f2830f4524f7b6` |
| CLI MP4 export (`14.0 s`, `240.62 fps`) | `0aa9ad19854fa10da264a2930c6a8bea1299698e9594e6f26671835a5411db99` |

- `codesign --verify --deep --strict` passed on `/tmp/os3-mac-ci-6c0d/OpenScreen.app`
  (`CFBundleShortVersionString = 3.0.0-rc.1`).
- **Filmed real-OS verification (Apple M1, `1920×1080`, `FR` AZERTY, `138.70 s` H.264, `76/76`
  PNGs inspected):** **15/15 PASS (0 P0/P1/P2 failures)**:
  - HUD hover tooltips, Device settings (`4K` default, filtered `CADefaultDeviceAggregate`, `Esc`
    dismissal releasing camera), vertical toggle + 6-dot drag, and menu bar tray (`About
    OpenScreen`, `Check for Updates`).
  - Native macOS menu bar (`OpenScreen | File | Edit | Window`) and layout-aware FR AZERTY `⌘Z`
    for both Transcript editing and Composition slider checkpoints (`Padding 88% → 45%`).
  - `Dual Frame`, `Vertical Stack`, and `Camera Only` render live in both paused and Metal
    playback (`P0-1`), with `Circle`/`Rounded`/`Square`, 9-anchor grid, and inert ONNX camera
    background hidden.
  - `Color` tab hides `Animation`/`Blur`; `Window` device frame (`Light`/`Dark`) renders live;
    Wordmark/Presets/AI Settings/Export all dismiss on `Esc`; Transcript `Generate` opens a clean
    localized setup sheet (no raw `OpenScreenCore(3)`).
  - Single-key hotkeys `z`/`s`/`t`/`a`, Zoom `3.5×` + inline Delete buttons, full Annotation
    inspector (`Text | Arrow | Blur | Image`) with live Arrow/Blur preview, and zero Clip 1 cursor
    leak on Clip 2.
  - 4-tab V3 AI Settings (`MCP | Chat AI | Transcription | Voice & Lip-Sync`, unclipped `Port
    47821`, `OpenAI API -> gpt-4o`, local Whisper controls), Export GIF (`Size` + `Loop GIF`),
    full Français localization, clean Empty State CTA + disabled `Export`, and packaged
    `openscreen-cli` zero-copy `h264_videotoolbox` export (`14.000 s` in `1.745 s`, `240.62 fps`,
    `usedCpuFallback: false`).
  - Minor `P3` polish notes: FR AI Settings 4th tab truncates (`Voix & Synchro labi…`); disabled
    `Export` label contrast is dim on empty state.
- **Skipped (`Partial / Hold RC`):** live ScreenCaptureKit screen & microphone capture (OS TCC
  denied; zero TCC bypasses attempted), physical webcam, Developer ID notarization + in-place
  updater, and paid cloud generation (`allowPaid=false`).

## Integration package at e25d7b5b7 (P3 polish + M1 VideoToolbox & Metal Whisper pass)

[macOS workflow 50311356586](https://github.com/getopenscreen/openscreen/actions/runs/50311356586)
(rerun job `155199762134`) built the packaged DMG from
`e25d7b5b7af320a96bd79e5c2b63e332538f99af`.

| File | SHA-256 |
| --- | --- |
| CI DMG (`e25d7b5b7`) | `cc0ed74d9e225684e6e2365dc565afb397ffa5391b3846bd3d0d4fe7fb64724b` |
| `OpenScreenApp` | `48ec8da6599c47437a547d0a6d529f097d1ee0a5723de9511673bccd58d57143` |
| `openscreen-cli` | `93f1d7efd776cb0ff9aee4b0ce73c0834fcf6a9f45f44f5a94f2830f4524f7b6` |
| `openscreen-mcp` | `117167cab26eacff8a9b770168517702ad5b562dc4de6d2eef6e173b71304d43` |

- `codesign --verify --deep --strict` passed on `/tmp/os3-mac-ci-e25d/OpenScreen.app`
  (`CFBundleShortVersionString = 3.0.0-rc.1`).
- **P3 visual re-verification (Apple M1 `1920×1080`, real OS input): 2/2 PASS:**
  - Empty-state disabled `Export` / `Exporter` button renders cleanly with muted light foreground
    on neutral dark surface + border (`01_mac_empty_export_btn.png`, `03_mac_fr_empty_export_btn.png`).
  - French `Réglages IA` displays all 4 tabs (`MCP | Chat IA | Transcription | Voix & Synchro
    labiale`) completely unclipped with zero `…` ellipsis (`02_mac_fr_ai_settings_4tabs.png`).
- **Apple M1 hardware acceleration pass:**
  - `openscreen-cli export` (1080p60): `[pipeline] video encoder: h264_videotoolbox (zero-copy VT)`,
    `usedCpuFallback: false`, **`74.73 fps`** (`240 frames` in `3.21 s`, `6,079,939 B`), decode
    exit 0, `I: -15.8 LUFS`, `Peak: -13.8 dBFS`.
  - `openscreen-mcp transcribeFile` (`ggml-small-q8_0.bin`, `5.16 s` speech WAV): `11.25 s` wall
    (including cold model load + Silero VAD), accurate word-level timestamps verified.
- **Skipped (`Partial / Hold RC`):** live ScreenCaptureKit screen & microphone capture (awaits
  one-time human TCC grant on M1; zero TCC bypasses attempted), physical USB webcam (M1 host has
  `OBS Virtual Camera` + `BlackHole 2ch`), Developer ID notarization + in-place updater, and paid
  cloud generation (`allowPaid=false`).

## Integration packages at 96cf3e87f & b9b2fe305 (Autonomous Updates, Diagnostics, Export Cancel, ONNX & Deep Parity)

- **Live GUI Update Check, Diagnostics & Export Cancel (Apple M1 `1920×1080`, real OS input via Rusuban on `96cf3e87f`, CI [50319129496](https://github.com/getopenscreen/openscreen/actions/runs/50319129496), `OpenScreenApp` `60516ae0…`): 3/3 PASS:**
  - **Local-feed `Check for Updates` (`OPENSCREEN_UPDATE_URL=http://127.0.0.1:8768/latest` -> `v9.9.9`):** **PASS.** Native `NSAlert` rendered `Update available: v9.9.9` / `You are currently running v3.0.0-rc.1.` with `Open Release Page` + `Later`, loopback logged `GET /latest UA=OpenScreen-Native/3.0.0-rc.1`, dismissed cleanly.
  - **Live `Save Diagnostics` ZIP:** **PASS.** Native `NSSavePanel` wrote valid `1,258 B` archive (`zipfile.testzip() == None`, 3 entries: `diagnostics.json`, `settings-redacted.json`, `project-summary.json`), **0 secret leaks**.
  - **Live Export Cancel mid-render (`manual-e2e-checklist.md:861`):** **PASS.** Tested both modal `X` and explicit `Cancel Export` mid-encode (`Rendering 120 / 720` at 1080p60 MP4): observed live `.openscreen-mp4-64148-1.partial.mp4`, confirmed `0` `.partial.*` files after cancel and seeded sentinel `existing_target.mp4` (`9d0cbc0f…`) byte-identical.
- **Autonomous E2E + ONNX Bundling + Deep Parity on `b9b2fe305` ([macOS CI 50322117667](https://github.com/getopenscreen/openscreen/actions/runs/50322117667), job `155247949802`, Apple M1 `h264_videotoolbox`): 5/5 PASS:**

| File (`b9b2fe305`) | SHA-256 |
| --- | --- |
| CI DMG (`b9b2fe305`) | `97a942649f9b316578ef1cb77498b323deecf345bb04baf8176f5ea2bd551198` |
| `OpenScreenApp` | `634d6b6db290c3a6ec887bec23bd0ee92d4e156bd4dd58468a4b7bdb0aeee408` |
| `openscreen-cli` | `e2f00a18af940b0b0a91c9f7b5aebe9e723d949726b9a8547cb2534cb38e5a61` |
| `Contents/Frameworks/libonnxruntime.dylib` (22 MB) | `75e18d9309888e0364a6c33b7fc172172ac3a823322d9be499aa0469edb70e3a` |

  - `codesign --verify --deep --strict` passed on `OpenScreen.app` with bundled `Contents/Frameworks/libonnxruntime.dylib` (22 MB) and `Contents/Resources/mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx` (447 KB).
  - **Speed + Trim + GIF + HTTP MCP (`e25d7b5b7`):** `h264_videotoolbox` `249.75 fps`, `210/210` packets (`0.0 ms` A/V delta, `0` `atempo` silence holes, `-15.9 LUFS` / `-12.9 dBFS`), 7 s colour-rich GIF (`0.512 s`, 105 frames, decode exit 0), HTTP MCP unauth `401` / auth `35` tools; `BlackHole 2ch` AVFoundation audio capture probe passed (`48 kHz` stereo AAC).
  - **Deep Parity (`b9b2fe305`, 5/5 `allPass: true`):** MCP-15 2× speed + trim SRT/WebVTT (`0.25–0.75 s`, `3.00–4.50 s`, `180/180` packets, embedded captions MAD `0.380/0.387` vs `0.000` gap); `16×` max speed (`68/68` packets, `0` silence holes); Glass Lens + Mouse Clicks with speed-region timing fix (`0.50 s: -29.81 dBFS`, old raw `1.1 s: -120.0 dBFS`, post-trim+speed `2.00 s: -29.71 dBFS`, `cursorShow:false: -120.0 dBFS`); imported audio bed (`-55.90 → -39.09 dBFS` fade-in, muted `-120.0 dBFS`); AI Camera Background ONNX Cutout (`60/60` frames, 0 errors — note: live Metal SwiftUI preview segmentation remains a separate follow-up; ONNX export parity is complete).
- **Still open (`Partial / Hold RC`):** one-time human Screen Recording + Microphone TCC grant on M1, Developer ID signing/notarization + in-place updater, live SwiftUI preview camera cutout, and paid cloud generation (`allowPaid=false`).

## Integration package at c593bc0c1 (ONNX Live Metal Preview, Permissions/OBS/Record Fixes, Native Self-Updater & `ui-spec` SSOT)

- **Packaged CI Build ([macOS CI 50397366764](https://github.com/getopenscreen/openscreen/actions/runs/50397366764), `c593bc0c1`, 100% GREEN including `PermissionsAndUpdaterTests`, `WebcamSegmentationTests` & `UiSpecParityTests`):**

| Artifact (`c593bc0c1`) | Size | SHA-256 |
| --- | --- | --- |
| `OpenScreen-macOS-arm64-3.0.0-rc.1.zip` | 51.31 MB | `af911d975855fbcb08d90d851a35f57a5b4c65e3b995897ca1b317962ee89420` |
| `OpenScreen-macOS-native.dmg` | 55.41 MB | Verified via `.dmg.sha256` |

  - Verified `Info.plist` includes `NSAudioCaptureUsageDescription` and `NSCameraUseContinuityCameraDeviceType=true`; bundled `Contents/Frameworks/libonnxruntime.dylib` (22 MB) and `Contents/Resources/mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx`; fresh `--probe-screen-access` subprocess executed cleanly.
  - Wired stateful ONNX webcam segmentation (`os_mac_segmenter_*` + Metal `os_webcam_fragment` Cutout / 21-tap Vogel bokeh Blur / Custom background) into live Metal preview and paused stage; fixed `WebcamCaptureManager` to attach `AVCaptureDeviceInput` before negotiating `sessionPreset` (OBS Virtual Camera preview fix); fixed Permissions stuck blue `Grant Access` (System Audio `.requested` + Accessibility persisted request + stop polling on window close); unified Record tab with `Add to current project` toggle, live camera preview, mic selector + 12-segment VU meter, and countdown.
  - Live M1 loopback `latest-v3.json` (`9.9.9`) self-updater: `OpenScreenApp` background-downloaded & SHA-256-verified `OpenScreen-macOS-arm64-9.9.9.zip` (`53,806,966 B`) into `OPENSCREEN_UPDATER_CACHE_DIR/9.9.9/`, and **did NOT alter or replace the app bundle on quit (`MAC_NO_INSTALL_ON_QUIT_OK`)**.
  - Added Developer ID signing + Apple `notarytool` notarization + stapling support to `package-macos-native.sh` and manual `.github/workflows/release-native.yml` (reusing the 6 existing v2 release secrets; awaits explicit user approval to dispatch).
- **Still open (`Partial / Hold RC`):** dispatch signed/notarized `release-native.yml` (so TCC grants stay sticky across updates), human M1 live capture pass with OBS Virtual Camera + BlackHole 2ch, and close remaining tracked `ui-spec` macOS P0/P1 gaps (`16 P0` including Record `recAutoZoom`/`recHideDesktopIcons` wiring, Media detail drawer, Timeline Layout lane & zoom/navigator, interactive Webcam Crop, Captions customize/translate/SRT, Edit Clip end-trim).

## Integration packages at 15c9c8b59 & 0e2486842 (100% UI ISO Live Computer-Use Visual Audit & Re-Verification)

- **Baseline Audit (`15c9c8b59`, [macOS CI 50417711793](https://github.com/getopenscreen/openscreen/actions/runs/50417711793), real Apple M1 `macOS 27.0.1` `1920×1080`, FR AZERTY, staged in `/tmp/os3-visual-iso/OpenScreen.app`, `OPENSCREEN_DISABLE_CONTENT_PROTECTION=1`, `allowPaid=false`, `/Applications/Openscreen.app` untouched):**
  - Verified all 8 canonical `ui-spec` surfaces across 53 full-desktop screenshots against v2.5.0 visual references (`OpenScreen-macOS-arm64-3.0.0-rc.1.zip` SHA-256 `4fdc460fa87eb9429bd4c299da17101aac80f9a8c22460bbf7aee77e7a41994d`, `OpenScreenApp` SHA-256 `3542083a8a0d82aa483805437f5721039f52c6a250bce0386b8ef0b71765a71b`, `codesign --verify --deep --strict` PASS).
  - Uncovered **4 actionable defects**: (1) **P1** `Webcam crop` header `↻ Reset` button unresponsive due to `.scaledToFill()` thumbnail hit-test overflow above `.clipped()`, (2) **P1** Edit Clip Clip 2 (`6.0s` at `[8..14]`) showing `0:14.0 Original duration` from raw `timelineEndSec`, (3) **P1/P2** Notes window collapsing to `390px` and clipping `▶ Teleprompter` → `▶ Telepromp...`, (4) **P2** Permissions window truncating 3 descriptions with `...` and rendering Light Aqua in Dark mode.
- **Converged Post-Fix Package ([macOS CI 50470545481](https://github.com/getopenscreen/openscreen/actions/runs/50470545481), `0e2486842`, full Swift XCTest suite incl. `testEditClipSecondClipUsesSourceDurationInsteadOfTimelineEnd` GREEN): 4/4 Targeted Visual Re-Verification PASS (0 remaining actionable defects):**

| Artifact (`0e2486842`) | SHA-256 |
| --- | --- |
| `OpenScreen-macOS-arm64-3.0.0-rc.1.zip` | `1ea8f59f76e0ce3429d93dc1a1e6c8cc160f38806686d7f591f5d554f09aee7f` |
| `OpenScreenApp` (`codesign --verify --deep --strict` PASS) | `6de9a272795a7ce1a2bbeb993a069f7c085c92135fb09377c6c2aaecefea7706` |

  - Verified live on M1: single click on `Webcam crop` header `↻ Reset` immediately resets `1.98×`/`198%` crop and live PiP back to `1.00×`/`100%`; Edit Clip Clip 2 displays `0:06.0 Original duration` & full-width `0:06.0` trim bar; Notes opens with unclipped `▶ Teleprompter`; Dark Aqua Permissions modal wraps all descriptions cleanly with zero `...`.
  - Cleaned `/tmp/os3-visual-iso` and released Rusuban lease (`mac` probed `FREE`).
- **Honest TCC / Hardware Boundary (`Partial / Hold RC`):** `OBS Virtual Camera` and `BlackHole 2ch` were detected and selectable in HUD Device Settings & Record tab (Accessibility `Granted`), while live camera preview stayed black and mic VU stayed at `0` because Camera & Microphone TCC remain `Grant Access` for the temporary `/tmp` bundle (zero TCC bypass). Dispatch signed/notarized `release-native.yml` and run human M1 live capture pass before RC promotion.
