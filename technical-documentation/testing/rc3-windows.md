# OpenScreen 3.0.0-rc.1 on Windows

**2026-12-18 · Partial.** This is a working qualification log. Each pass applies to the
archive identified below. The same product version appears on multiple test builds.
Retest each failure on the frozen candidate before making a release decision.

## Environment and inputs

Real OS input and screenshots on the dedicated Windows 11 Enterprise LTSC 24H2 x64
VirtualBox guest at 1024 × 768. Two virtual CPUs, 6 GB RAM, no 3D acceleration. The guest
has a null audio backend, input forwarding disabled and no camera. Each portable build gets
its own settings and project directory. The recording HUD was visible during testing.
Only disposable recordings and synthetic inputs were used.

The [Transcript checks](transcript-v3.md) use a 45 s project. A is a 12 s counter with
speech and a green clock as the camera. B is 6 s of speech. C is 10 s of silence.
D is a second occurrence of A. E is 5 s with the clock and no speech. H denotes an
inserted hold. The gallery variant has 16 items. Individual screenshots are identified
by their local case name below. No desktop captures or user profiles ship with the app.

## Window, timeline and transcript regressions

| Pass | Source | SHA-256 of portable ZIP |
|---|---|---|
| W1 | Working tree at `536ad7e8d` | `bbe69efd6f7a880dfd0c8bece20fad6fb6ae9bae2f2947f6b4eaef5bd75292c4` |
| W2 | Working tree at `536ad7e8d` with fixes | `61ffd4b400e4ae936d203b696bb87a834a95ffd66f92e897eb03c7cd3fccb4dd` |
| W3 | `24f65895c975e508085171452d38e51d29086264` | `d2ae3f8294b71ba6253cd8c59da82aeaddbcde0f5de2d32d9a1a05678a658437` |

- W1 opened partly outside the work area. Maximizing exposed the controls. French labels
  were clipped or untranslated. W2 opened inside the work area and showed the complete
  start button and settings. The clip inspector still overlapped after resizing.
  W3 fixed that layout at 720 usable pixels (`p3-clip-layout`).
- W1 recorded a real screen through the HUD. Typing over silence left the 9.35 s clip
  intact. Insert produced three clips and 10.8 s. Plain backspace preserved duration.
  A second consecutive Ctrl+Backspace cut the following silence. After fixing the
  caret anchor, W2 shortened 47.6 → 47.1 → 46.6 s inside H. Dragging its trim handle
  kept Transcript open. Restoring from the margin returned to 47.6 s.
- W1 camera preparation redirected to settings without a key. No camera gave a visible
  message. W3 recorded silence, showed elapsed time and a meter, then returned an
  explicit quiet-microphone error (`p3-mic-error`).
- W2 entered accented text and extended only the 0.1 s shortfall. The menu could obscure
  the caret and generation looked available during the shortfall. A one-second cut in
  the final pause and its restoration left the play time unchanged after restoration.
  Typing “Démo vidéo” five seconds into C used existing footage. Inserting “Pause” into
  that text added 0.4 s. Reopening kept 48.1 s and six requested passages.
- W2 scrolled through the last media card and import action. The blur slider moved
  from 0 to 63 to 19 with live preview. Both splitters responded to dragging.
- W3 Ctrl+End followed by “Fin” wrote into the last pause at 6.1 s on a 6.9 s project.
  A failing regression test reproduced the shared offset error. The final pause now
  has distinct start and end offsets for both keyboard and microphone.

## Same recording in 2.5.0 and V3

The official Windows 2.5.0 installer has SHA-256
`86b5ccda1f05824b6d34da515f3f343e52472f962a9e9474f6200889f437c29d`.
The baseline HUD recorded 7.634367 s. The editor added a cut from 2.07152 to 2.816336 s.
Save and export produced a schema 9 project without legacy settings and a 6.9 s MP4.
The original project stayed unchanged, SHA-256
`e2a870ad4ad477bbe0818e52b14b9e2e0e7a7750f6ffa319d88594afc06ffaf0`.
Use a fresh copy for each pass.

W3 restored the trim and the transcript marker at 2.1 s. The two exports contained
207 frames each at 30 fps, 1368 × 1080 H.264 with AAC. Image inspection found a flat
dark background instead of the default wallpaper. The shared scene builder now falls
back to wallpaper 11 only when no background was saved. An explicit solid color stays
intact.

| Export | SHA-256 | Checks |
|---|---|---|
| 2.5.0 | `1252cf1efbec5f405df64492c8d368d5e1a3af7b87e8116b16b390c806a16f4f` | Baseline with one cut |
| W3 | `e877c2cb94b4c6385015e6c6822c3408fab05cdea895f410f958c75d494d7ccf` | Timing matches, background fails |
| W2 multi-clip | `f3b576a106cd30ba1d79a0c0aef1d93a8e00e605b0c65fcd8371313236fa148c` | 1443 frames at 30 fps, 584 × 360 H.264/AAC. Counter freezes at A 0.84 and C 5.76. Camera absent on B and C, present again on D. Captions split around the insertion. |

## W4 on the integration revision

The ZIP from `aaa66cfdc0228f4b0b1fdd1dc6d404eb7a3dd8a7` had SHA-256
`25716a78556c1bd284eab1329befe4c9528c7b4e7e0161d9d3ce7afafce7a96c`.
The guest checked the transfer hash, version and schema. The original 2.5.0 project was
copied again. Its re-export `44e108dccea66cba12ab5cb957536c557e0141fd2e560c2983f3965f3de3cde5`
returned the original wallpaper at 0, 2, 4 and 6 s with unchanged dimensions and duration.

- **TR3-07 failed.** Ctrl+End now selected Insert and appended “Fin” at 6.9 s. The timeline
  grew to 7.3 s, but FFmpeg could not select stream 0:v:0 for the freeze. This affected
  variable frame rate input at EOF. Reproduce in the packaged app or run MCP-12 using the
  exported QA source and a copy of the saved project.
- **TR3-17 failed.** In a copy of A–E without transcripts, the local Whisper button recognized
  six words in A. The result still belonged to the asset shared by A and D, and neither
  occurrence had word references. Inspect the saved JSON as well as the picture.
- **MCP.** A separate Rust harness ran against both packaged binaries on the guest,
  without a developer PATH. All nine cases then implemented passed in 130.78 s. They
  included real local recognition, migration, cached voice and camera, and reconstruction
  of a missing hold. The MP4 had SHA-256
  `70661ec357381aa876483a66be368bcee53974ac9b8c429f416fc262f1bd0d45`.
  These results do not cover the later avatar, end frame and consent tests.
- During the next desktop pass the VM lost its session. The hypervisor reported a Windows
  bug check 0xA followed by a boot stall. The cause was undetermined. Record any retest
  against its own archive rather than inferring a pass from the earlier session.

## W5 on the first release branch revision

The portable ZIP at `c790f2d96c4e70b4d9fc63f3c8e58e19f15e8e53` was verified on the
guest after Windows restarted in automatic recovery. Its SHA-256 was
`50baf8500d173e47ec30092287450fb67f6aeb7ede2f86e7bcb5c4b911aa2aeb`.
The original 2.5.0 project still matched its initial hash. A cold start and the normal
Windows restart option recovered the session. No snapshot was rolled back.

- **TR3-07, last frame retested.** In a fresh copy of the 2.5.0 project, Ctrl+End and
  typing “Fin” at 6.9 s produced a separate hold ending at 7.3 s. Saved and exported
  at 1368 × 1080, 30 fps. The MP4 decoded for 7.3 s. The last picture and wallpaper
  were visible at 6.6, 6.8, 7.0 and 7.2 s. SHA-256
  `93897c014b6d989ed0e7f6a3e15a742acb61ec6b86abae872925663eaac66f2e`.
- **TR3-17, local recognition retested.** Started local Whisper in A, then clicked D at
  28.0 s during recognition and saved with D selected. On disk A used a separate asset
  and had six word references. D kept its asset with zero references. The other clips
  also had zero. Selecting A displayed the expected six words. See
  `p5-local-stt-move` and `p5-local-stt-saved`.
- The host harness passed the first 12 packaged stdio checks. The new read-only check
  failed on this archive. A legacy avatar action reached provider setup without edit
  permission. The subsequent fix rejects these operations before examining credentials.
  No API key was configured and no paid request was made.

### Cached media in the desktop app

A separate test program used the same synthetic media inputs as MCP-03 and retained
the temporary project for the real editor. It invoked the packaged MCP server without
credentials. The insert “Bienvenue” had a 660 Hz tone and a blue PiP for 0.4 s before
4 s of moving footage. This is a cache and layering check, not a likeness test.

- Clicked the voice marker at 0.0 s. The saved project retained two clips and the typed
  word. It had zero audio tracks, with animated webcam still enabled. **+ Voice** and
  **Generate** offered two cached items. Confirmed and opened Media, then returned
  to Transcript. Both markers were visible again.
- Clicked the camera marker. The overlay disappeared. The saved file kept one voice
  track, switched the insert to `hide-webcam` and removed the animation path.
  **+ Camera** and **Generate** showed “1 en cache · Voix conservée”.
  Confirmation restored the picture and both markers without changing the text, voice
  track count or 4.4 s duration. See `p5-camera-only-cached` and
  `p5-applied-camera-only`. The cached run was too short to qualify slow cloud jobs.

## W6 on the release branch

Verified the Windows product version and portable ZIP from
`aba007c303b129588fba22be8dfc4ff4feb64571` after transfer to the guest. SHA-256
`63477a5e74d81bc3276473c8e36d1b927fcdf9474e9cbaad9a6bfa10373e1b70`.

### Erase and restore in a multiclip export

Selected “One two” in A and pressed Backspace. The saved document had a single
narration mute at 0.500–2.533 s. Word counts went from 6 to 4 in A and stayed at
6 in D. Clicking the first voice marker restored “One” alone and moved the start of
the mute to 1.517 s. Clicking the next marker restored “two”, removed the mute and
returned A to six references. Each state was saved and inspected.

Both desktop exports were 45.000 s, 584 × 360, 1,350 frames at 30 fps. The decoded
video had the same SHA-256 in both files,
`e8a747eeae0c2d6ec60cb6a6cb0e6fb4c1d12a8840edbceac4f2f80d6a8695db`.
Video inspection showed the same screen and camera clocks on A and D. The audio
was decoded to mono, signed 16-bit PCM at 48 kHz. RMS levels were measured inside
the edits to avoid the AAC transition at each boundary.

| Passage | After erase | After restore |
|---|---:|---:|
| A, 0.57–2.46 s | 0.000 | 3449.062 |
| D, 28.57–30.46 s | 3450.151 | 3448.275 |
| Following speech in A, 2.65–4.00 s | 2327.640 | 2327.292 |

The two MP4 digests were `64f184f34185276af033268efc6b3f19c9435fa6a8e572925b1fc940ab5d0cc9`
and `9132bfe3d82cbb9f37713d74d027a2d163ad3a3d2f22d5ae0169271df568b3a1`.
The original visual test names are `p6-mute-phrase`, `p6-restore-click` and
`p6-restore-click2`.

### Microphone

With the guest's null input, Ctrl+M in the first half-second pause stopped automatically
and displayed the French quiet microphone message. Switching to Insert and pressing
Ctrl+M again showed the fixed picture, elapsed time, level meter, Cancel and Stop.
Esc then Save left five clips, no new audio, no hold and no mute. This exercises the
negative path and cancellation during capture. It does not exercise a live microphone.

### Trims, duplicate clips, speed and audio

Duplicated D with Ctrl+D, extending the project to 57 s. Dragging the right trim
handle across C and D produced one 4.218 s red pill. The saved source intervals
were 8.701–10.000 s on C and 0.000–2.919 s on D. Moving D past its duplicate moved
its start from 28 s to 40 s. Two pills were then visible. The same trim IDs and
source intervals stayed on their respective clips. Moving D back joined the pills.
One click on the margin marker cleared both trims and restored the 57 s duration.

At 26.468 s, adding a 1.5× speed region shortened the composition to 56.5 s.
Extending the region to 32.148 s across C and D and setting 2× gave 54.2 s.
The Windows inspector lacked the 2.5.0 slow and custom speeds. A WAV imported
via the audio picker persisted as music on D at 32.911 s, independent of narration.

The guest stdio run passed 12 of 13 cases. The redirected cache case failed while
setting up the test junction. It needed to run on a clean Windows PATH and inspect
the link without traversing it.

## W7 on the release branch

Verified the ZIP from `bd3387a019fe7ccac1c4ae9ba5cb2fd2f5f9fbeb`, SHA-256
`05c45ff4b69aa970a0080e6e6361af7df76594bce2d8584bad733d6657258940`.
All 13 [stdio cases](transcript-v3.md#headless-companion-checks) passed on the guest
in 60.50 s. The separate GitHub runner exposed a difference in the short and long
names of the same temporary folder. Reproduced on Windows by passing the actual
short name as TEMP. Retest both path forms on the next revision.

### Independent generated media on duplicated holds

In an isolated profile, loaded a local synthetic voice and camera from the cache,
duplicated the 0.4 s insertion, removed camera on the first instance and voice on
the second. Both kept the word “Bienvenue”. Saved the project and exported
`p7-layers.mp4` (SHA-256
`3eafc1be0ec5e5b67fbdfa9738a837e77503d6ae661e2acc81cb3128ccb4a89a`).
The file contained 144 frames at 30 fps. The first hold had a decoded tone
(RMS 4935.74), the second hold and remaining footage had silence. The blue camera
was absent through frame 12. It eased in over six frames, was fully visible from
18 to 23, then disappeared at frame 24. This agrees with the 0.2 s transition on
return from a clip without a webcam.

**Failed dimensions.** The export panel offered 320 × 180 but the encoder used
320 × 240. A native D3D11 test failed with 230,400 RGB bytes instead of 172,800.
After removing the independent minimum height, both real export tests passed.

### Speed control follow-up

With a development build on the VM, typing “1,125” gave 1.125× on both parts of
the same speed region. Escape abandoned a draft of “6”. The half-speed preset
extended the timeline to 62.7 s. Undo returned both persisted regions to 1.125×.
The shared V3 range at W7 was 0.25× through 8×. The effective upper bound
in 2.5.0 was 16×, as defined in SETTING_BOUNDS.playbackSpeed. W9 exercises
the resulting regression in older projects.

## W8 on the release branch

Verified the Windows ZIP from `5a2519b5e8695bf75e12a889e3fc1c45ade9ce75`, SHA-256
`b2757c3228ee8d318bd01bdda1e03ff4b2536b067190e5b5e3e637235edbdc09`.
The guest passed all 13 packaged stdio checks in 45.67 s. The harness had SHA-256
`979c95b1a35633537dcc093e87b0f642af138be46e9f6809571bb8a4b7d6b34d`.
The host repeated the short TEMP name regression. Both the short form and the ordinary
path passed. The CLI and MCP checks covered portrait and landscape output and rejected
out-of-range dimensions on both axes.

- **TR3-06/09.** Selected only the initial “O” of “One” using Shift+Right and typed
  “o”. A still had six words. Its new transcript started with “one”, D still had “One”
  on its own asset. One click in the left margin restored the original word on A.
  Two regression tests first failed with “w elcome” and “Wel l hell o”. They now check
  spelling, timing, continuing to type, backspacing, saving, reloading and restoring.
- **TR3-29/30/32.** Repeated W7's two-hold test using native desktop controls. The app
  wrote the requested 320 × 180 file. FFprobe and video analysis confirmed 144 frames,
  30 fps, 4.8 s. The decoded blue overlay grew from 62 pixels on frame 14 to 1,373 on
  frame 18. The two hold interiors measured 4935.744 and 0.000 RMS respectively. The
  remaining footage was silent. SHA-256 of `p8-layers.mp4` was
  `f8b1fb251aba62ed21b167c72de4101b0ae284d6ebc88cbb36d7da6015771041`.

### Tail of the timeline

Pressed Ctrl+End and typed “final”. A new 0.4 s hold followed E at 45.0 s.
Five plain Backspaces removed its five characters, preserved the 45.4 s total, left
zero word references in H and wrote a 0.4 s narration mute. Ctrl+End followed by
two successive Ctrl+Backspaces cut H and the last second of E. Both source intervals
were correct. A single scissors marker in the margin restored both trims and retained
the original mute.

**Failed transport display.** A click near the right edge of the trimmed ruler showed
45.0 / 44.0 in W8. The saved project before restoration has SHA-256
`3a1afeee35fd3cbf1fc2f58f1052121bbaee72bc6ed3686ba1fd2c7dcd349f97`.
The corresponding macOS and Linux cases also counted the trimmed tail in the displayed
total. The raw timeline projection in 2.5.0 intentionally retains overhang for mixing
audio. All three native transports now have a separate, bounded readout based on the
same walk of kept spans. Regression cases cover a speed region and a fully cut timeline.

### Across clips

In a fresh copy dragged from “six.” in A to the end of “The second” in B.
Pasted “Un deux trois quatre” once. The result was “Un deux trois” on A and
“quatre” on B. The clip boundary stayed at 12 s. D retained the original six words
and the project remained 45 s. Saved after the edit, undo and redo. Undo restored
the original shared asset and B's nine references. Redo restored the edited A asset
and eight references on B, with D unaffected.

## W9 on the release branch

Verified `b052770bfdcc4a49ba415304f709db7807a96375` on the guest. ZIP SHA-256
`8c5c550c511907df874ff7c91bc42c2c11d1d0274811214c1bc2804a2f997b95`.
All 13 packaged stdio checks passed in 50.90 s. The harness had SHA-256
`f6c191f03136034f3bfd73e14f7bf8f7a5b650784b7f615677b12046bccd94a4`.

- Reopened the exact W8 tail-cut project. The right edge now read 44.0 / 44.0.
  A single margin click restored the 45.4 s raw montage. Undo and redo followed
  by save retained the narration mute, with no residual cut.
- On a fresh untranscribed project, started Whisper in A, then selected D. The saved
  result gave A its own asset with six references and D zero. The Transcript remained
  open with the playhead at the start of D.
- **Failed gallery insertion.** Scroll reached card P. Dragging P onto the strip
  appended the full ten seconds. Dragging A onto the middle of the strip appended
  a 12 s clip at 165 s with zero references. The other two occurrences of the same
  source had six references each.
- **Failed 2.5 speed import on the host.** The 18 s test source had 16× on seconds
  1–17. The imported legacy field was 16 while its newly materialized range said 8×.
  Three input forms through CLI and MCP each produced 96 frames at 24 fps instead
  of 72. Both the raw-to-output clock and the inverse mapping now have tests for
  the 16× case. The direct application control follows the two-decimal rounding in
  2.5.0. Use the original project for the retest to avoid inheriting the old limit.

## W10 on the release branch

Verified `0eb4370a2c0a3ec1d7979d35353c460dcd18af78`. ZIP SHA-256
`c229b02a150387f0ff52b1468eb7290211c3f1df2b9cb9e2ae87f651ad63fbb6`.
The guest ran all 13 packaged MCP tests in 61.66 s. Runner SHA-256
`9fdf2b0311e71025204580b2a00b5c56d9ed33fa2372163e9d079937f27c748b`.
The MP4 and Whisper SRT matched the previous guest run.

- Retested the failed W9 library operation. Dropped A into the middle of the strip,
  then used **Add to timeline** with the same footage. Both new clips were appended.
  The four occurrences at 0, 28, 155 and 167 s each had six references. Saved,
  quit, reopened and used Ctrl+End. The preview showed A's last frame at 11.960 s
  and a transport time of 2:59.0 / 2:59.0. Changed “Four” to “four” in the last
  occurrence with Shift+Right. That clip gained its own asset. The other three
  kept their shared source and the original capital letter.
- Retested the speed field on a selection across C and D. The 16× entry persisted
  on both halves. French “1,125” became 1.13×. Undo and abandoning a draft of
  “6” with Escape restored 16×. The project showed 51.7 s at 16×. All six
  headless retests at 16× produced 72 frames each on the Windows host.
- A separate [Mac comparison](rc3-macos.md) exposed an incorrect progress total.
  The native export planner used the duration after cuts and before speed changes.
  The first failing Rust assertion expected 240 frames and got 300. W11 shares
  the frame calculation already used by the Windows progress display. The audio,
  compositor and encoded timeline are unchanged.

### Recovery after retyping

Used the correction and restoration controls in the actual panel in French.

- Replaced one letter in “One”, enabled **Voice**, deselected **Camera** and
  requested a review. The combined settings page explained the missing key. The
  10 s recording button reported the missing camera in French. Back returned
  to the review, then the original panel. No provider received a request.
- Restored the first word and replaced only the “w” of “two” with “o”. A saved
  “One too three.” and D retained “One two three.” Both had six references.
  Deleting text across a word boundary produced a voice marker and a separate
  correction marker. The two successive margin clicks recovered “One two”.
- Selected only “One” and erased it with Backspace. Typed “Un” in Overtype,
  saved, quit and reopened. The saved mute was 0.500–1.517 s and the original
  was still recoverable. Clicking the marker recovered “One”, cleared the mute,
  retained 45.0 s and left D unchanged. See `p10-erase-retype` and
  `p10-reopen-over`.

## W11 on the release branch

**3.0.0-rc.1** · [43624a262c84ea53df31960fc2587079fddc111b](https://github.com/getopenscreen/openscreen/commit/43624a262c84ea53df31960fc2587079fddc111b).
The Windows x64 portable ZIP matched SHA-256
`4bbb598023c891387a31850c76fe98bc74a8f11179e41e3ea3ac26a7be3d74b6`
on the build host and on the VM. Extracted 244 files, checked the GUI version,
validated the project with the extracted CLI and used a separate profile.

The host suite passed 326 tests across the app, core, CLI, MCP, evaluation
and Windows crates. The export plan regression now gives 240 and 75 frames
in the two test cases. Four additional media tests passed with the native
runtime. They cover D3D11 camera restoration and a trimmed hold, a decodable
FFmpeg still and selective voice muting in a duplicate with replacement audio.
Physical camera streaming was excluded on the host.

### W11 checks on the VM

- All 13 [MCP checks](transcript-v3.md#headless-companion-checks) passed against
  the extracted binaries in 55.80 s, including the local Whisper model. Harness
  SHA-256 `409ebf6b894cb09ddb4515e9190c288218d3299e81d1a7d9bd1ae2615db23ddd`.
  The VM MP4 was `70661ec357381aa876483a66be368bcee53974ac9b8c429f416fc262f1bd0d45`.
  The SRT was `153603d159e6de2659f0be8b7821f3ccb769e1121efbede3a7d29df3ee7cb2ad`.
  The Windows host passed the same 13 checks in 14.31 s. Independent decoding
  of the host MP4 found the blue camera in frames 0–9 at 25 fps. Its 0.4 s hold
  had RMS 4935.74. The remaining footage measured 0.00 RMS. Video inspection
  verified the disappearance of the overlay at 0.4 s and the counter advancing.
- **Gallery**. Repeated the drag and add actions. Four occurrences of A at 0,
  28, 155 and 167 s kept six references each. Total duration 179.0 s.
- **Correction**. Selected just the middle letter of “two” with the keyboard
  and entered “o”. A read “One too three.”, D read “One two three.” and
  both had six references. Restoring A returned the original words.
- **Final hold**. Inserted “final” at 45.0 s with Ctrl+End. Five plain
  Backspaces removed its five characters. The 0.4 s hold remained, with zero
  word references and a mute. Two consecutive Ctrl+Backspaces cut H and the
  last second of E. The readout was 44.0 / 44.0 with one red pill and two
  saved source intervals. Clicking the margin restored 45.4 s with no trims
  and retained the mute. See `p11-end-cut` and `p11-restore-cut`.
- **Recognition in the background**. Started local Whisper in A, selected
  D and saved. Only A had a new asset and six recognized words. B, C, D
  and E had zero. The active clip was D at 28.0 s with Transcript still open.

### Independent voice and camera in W11

Opened the synthetic cache fixture in the editor. Clicking the camera marker removed
the overlay and left one narration track. **+ Camera** and **Generate** offered
“1 en cache · Voix conservée”. Confirmed, switched to Media, returned to Edit
and saved. The original narration ID was unchanged and the camera was visible again.
The request completed too quickly to certify responsiveness during a long request.

Duplicated the hold. Removed the first camera and the second voice, saved and
exported in the GUI using **Source** at 30 fps. Both occurrences retained
“Bienvenue”. The first had the only narration track. The second had the only
camera. Video inspection and independent RGB and PCM measurements on
`p11-layers.mp4` found 144 frames at 320 × 180 and exactly 4.8 s of audio.
The tone in the first hold measured 4935.744 RMS. The second hold and remaining
footage measured 0.000. The blue camera appeared on frames 14–23 only, with the
expected transition. MP4 SHA-256
`f8b1fb251aba62ed21b167c72de4101b0ae284d6ebc88cbb36d7da6015771041`.

### 2.5 import and new recording

**Pass for the legacy project**. Opened an isolated copy of the 2.5.0 capture in W11.
The existing 0.745 s trim survived. Ctrl+End and typing “Fin” extended playback from
6.9 to 7.3 s. The GUI export contained 219 H.264 frames at 30 fps, 1368 × 1080 and
7.300 s of AAC. Its SHA-256 matched the earlier successful W5 export exactly.

**New recording**. The French Record tab displayed the complete start label and
description at 1024 × 768. Selected the real VM display, recorded through the HUD,
paused, resumed, stopped and reopened in Transcript. The take was 18.9 s. In Overtype,
“Démo vidéo” occupied 5–6 and 6–7 s without changing duration.

**Cursor regression**. With editable cursor enabled the new recording had an empty
56-byte cursor file. This was also true of the first W1 capture. Running the same
bundled sampler for four seconds on the isolated VM produced 246 samples including two
clicks. Windows reported a hidden cursor with a null handle for each one. The Rust reader
had required a string, so it dropped every sample. The 2.5.0 reader accepts null and
preserves the hidden flag. The first new unit test reproduced the deserialization error.

### Reproducing the timestamp and first-frame errors before W12

The initial fix restored 727 samples, but timestamps ended at 8.194 s for a 12.440 s
recording. The guest's synchronized wall clock advanced only 3.076 s during a four-second
sampler run. Windows capture uses a monotonic timer. Using it to time the incoming
sampler events and the HUD pauses gave 791 samples ending at 12.898 s for 12.930 s of
video. Hidden clicks did not produce unintended auto-zooms.

The first sample arrived at 13.8004 ms. Decoding the first two video frames revealed
a large arrow in frame zero only. The new recording writer carries the last cursor
state before recording into frame zero as a move, so a hidden pointer stays hidden
and the Record click is never replayed. The unit test covers that boundary as well
as hidden clicks, visible handles, startup, multiple pauses and encoder shutdown.

## W12 on the release branch

[Source aedae1fa309a1628f9233fe8e8a49449a4e399ab](https://github.com/getopenscreen/openscreen/commit/aedae1fa309a1628f9233fe8e8a49449a4e399ab).

W12 includes the cursor timing correction and feedback for an explicit voice or camera
exclusion. The revision passed 330 host tests in the same suite as W11 and four
additional media checks. All ten Windows capture tests passed. The opt-in cases cover
real encoding, mixing and decoding on the build host. The hardware camera test stayed
off. Clippy passed for the six crates without the optional FFmpeg features. The
compositor build has existing warnings.

The portable ZIP had SHA-256
`5821c7438b3898d4cf2bf8a3799aab80e8a2d34de188a0df2672015b8d87e2c0`.
All 13 [stdio cases](transcript-v3.md) passed against its CLI and MCP in the guest
in 49.99 s. The rendered MP4 and SRT matched the previous pass byte for byte.

### Recording and cursor timing on W12

The desktop run used Display 1, all audio inputs off, editable cursor on, a pause and
a resume. The sidecar starts with a hidden move at zero and stores 777 samples in
time order. The last sample is at 12,600.4866 ms on a 12.65 s clip. Four hidden clicks
created no automatic zooms. The 912 × 720 export has 380 frames at 30 fps. Comparing
the same two frames as in the earlier reproduction confirmed that the spurious arrow
is gone. MP4 SHA-256
`e38a98724072a8df65422e545f8486e74cde649e0a26a83ca156f003dba97bcb`.

### Editing, generation and legacy media on W12

- Adding footage by dragging and using the tile command produced 18 clips. All four
  occurrences of A at 0, 28, 155 and 167 s had six word references apiece.
- Replacing the middle letter of “two” with “o” on A left D unchanged. Restoring voice
  restored “two”. Typing “final” at the end and pressing Backspace five times left a
  silent 0.4 s hold. Two successive Ctrl+Backspaces cut that hold and one second of
  the preceding clip. The document held two clip-relative trims, the timeline showed
  one continuous cut and the transport read 44.0 / 44.0. Restoring the marker brought
  the muted hold and 45.4 s duration back.
- Started local Whisper for A, then selected D while recognition ran. Six words landed
  on A and zero on D, including after saving. The first save during inference had zero
  refs on both, which was expected.
- Restored the camera on a cached insertion to the underlying absence of a camera.
  Camera-only review offered one cached item and kept the voice. Confirmed, navigated
  between Media and Edit, duplicated the hold, removed camera on the first instance
  and voice on the second. Both kept “Bienvenue”. The 320 × 180 export has 144 frames.
  Blue camera pixels appear only in frames 14–23. PCM RMS was 4,935.744 on the first
  hold and zero on the second and the tail. Independent video review at 0.1, 0.6
  and 0.93 s confirmed the camera appeared only on the duplicate. SHA-256
  `f8b1fb251aba62ed21b167c72de4101b0ae284d6ebc88cbb36d7da6015771041`.
- Opened a new copy of the stable 2.5.0 project, retained its 7.634367 s source
  and 2.07152–2.816336 s trim, then inserted “Fin” at the end. The export is
  1368 × 1080 at 30 fps with 219 frames and 7.30 s of audio. SHA-256
  `93897c014b6d989ed0e7f6a3e15a742acb61ec6b86abae872925663eaac66f2e`.

### Silent recording follow-up

With automatic transcription enabled and no models installed, a recording made with
both inputs off could start a Whisper model download. Missing audio metadata by itself
cannot distinguish old projects from video-only files. The Windows worker now probes
those files before fetching a model. An unknown result keeps the previous fallback.

In a separate development build with executable SHA-256
`a633f3449e3047b99b4140a5f7a6252309fffbf065f09d201270656d936082a6`,
a fresh 12.7 s silent capture started no model download. Manual transcription showed
“Cette vidéo ne contient aucune piste audio.” No model or partial file appeared in
the clean profile. The regression test also covers legacy media with audio, an
inconclusive probe and known audio tracks.

## W13 on the release branch

[Source 5c1f76f5c9274ac6bf92e4f1c737b0a5256a0bec](https://github.com/getopenscreen/openscreen/commit/5c1f76f5c9274ac6bf92e4f1c737b0a5256a0bec).
The ZIP matched SHA-256
`9ac92e846de0b76d2701abf6d36855e832966a0c8bb686777f762fc35b9ff8d8`
on both machines. The extracted editor reported 3.0.0-rc.1. The VM ran all 13 packaged
MCP tests in 54.29 s. A new profile without Whisper models recorded Display 1 with audio
disabled. The sidecar had 785 monotonic samples through 12,732.8985 ms on a 12.78 s
clip. Automatic transcription downloaded nothing. The manual command displayed the
French missing-audio explanation above the button. An inventory found no model or
partial file. A file with real speech still passed through the separate Whisper check.

### Reproducing the decoder failure

The six-crate host suite passed 331 tests, and the additional four checks above passed.
A separate run of the full Windows compositor library failed one out of 583.
`pipeline_windows::tests::current_frame_requires_pixels_and_recovers_after_eof_seek`
also failed alone on the hardware decoder. Decode a real H.264 frame and seek to 10 s,
past the last frame of the short test clip. The seek returned no result, but the
previous picture still came back from `cur_frame()`. The lookahead had reached EOF in
a different buffer. The last uploaded CPU texture could also outlive its input frame.

The correction drops the decoded picture on an unsuccessful plain seek. It preserves
the last timestamp for deliberate holds. A playback peek at EOF must still preserve
the displayed frame. The extended regression now exercises all three operations in
sequence and checks that seeking back to zero works. The normal playback and export
paths can still hold the last webcam frame past the end of a shorter camera track.

## W14 on the release branch

[Source 79b926b654b38b2d0efad0e6740ecafb003d6302](https://github.com/getopenscreen/openscreen/commit/79b926b654b38b2d0efad0e6740ecafb003d6302).
The source change is confined to the Windows decoder. Its 23 targeted tests passed,
including recovery from EOF, an explicit hold after a plain seek and switching to a
clip with a shorter camera track. The full Windows compositor rerun passed 583/583
without skips. The six other Rust crates passed 331 tests on the host. The three
opt-in hold and layer render checks also passed. The separate packaged stdio run
covers the local Whisper case. Hardware camera input was unavailable on the VM.

### Short webcam and a later occurrence of the first clip

The case uses one second of C, 2.4 s of E, then a different occurrence of C for
one second. The camera on E is a separate 320 × 240 H.264 recording at 25 fps.
It has ten red frames followed by ten green frames and no audio. Its SHA-256 is
`f4cdef25a8ea275e46ced7d030a395873ca3ca7911c381c83a0df8427eb1a1bd`.
That leaves 1.6 s of E after the camera ends. Before the fix, the W13 GUI already
showed green at 2.8 s when seeking backwards from C and red at 1.2 s. The failing
case concerned the decoder API for plain seeks. The desktop comparison checks that
the intentional hold still works.

The ZIP from the draft release was checked again on the VM. Scrubbing back from the
last C reached green at 2.8 s, then red at 1.2 s. Playback reached 4.4 s and seeking
back to 2.8 s held the green frame again. The camera appeared only over E in the
export. Decoding the 132 output frames at 30 fps revealed a one-frame delay **inside**
E. At frame 42 the camera still showed red. The first green frame was frame 43,
although source frame 10 falls exactly at 0.4 s in E. See the [follow-up](#windows-checks-after-the-cut).

### W14 package and headless checks

The x64 ZIP contains 244 files. SHA-256 on both sides of the transfer was
`01fb1b9e1ecbba795562446e0d24a18cf24d29f8661971027d4041b3009a09f5`.
An isolated test executable (SHA-256
`395fb437dcfb9adb4eaa4fc8e4616f49a180a522799544028151889efdc93e84`)
drove the packaged servers over stdio on the VM. All [13 companion cases](rc3-mcp.md#release-retest-79b926b6)
passed in 64.53 s, including the opt-in cases and local speech recognition.
The MP4 hash was `70661ec357381aa876483a66be368bcee53974ac9b8c429f416fc262f1bd0d45`.
The SRT hash was `153603d159e6de2659f0be8b7821f3ccb769e1121efbede3a7d29df3ee7cb2ad`.

### W14 desktop checks

- The French start-recording button fit at 1024 × 768. Capture used WGC with
  microphone and system audio disabled. The HUD paused and resumed. The 16.5 s
  recording contained 990 ordered cursor samples through 16440.9188 ms, beginning
  with a hidden move at zero. Four hidden clicks created no automatic zoom.
  Neither of the first two exported frames showed a cursor flash. Asking for
  transcription explicitly explained the missing audio in French, above the action.
  The empty profile still had zero downloaded model files.
- With 16 gallery tiles, dragging a tile to the timeline created the 17th clip.
  After a control timeout we inspected the project before repeating any input.
  It still had 17 clips. Scrolling reached P and the import action. Adding from
  the gallery yielded 18 clips. Six words per occurrence were anchored separately
  at 0, 28, 155 and 167 s. The French vocabulary hint was clipped in the details
  panel. The separate development check below covers the fix.
- With Shift+Right, changing the middle letter of “two” made “One too three” in A
  and left D alone. The margin action restored “two”. At the end, typing “final”
  then pressing Backspace five times kept the silent inserted hold H at 45–45.4 s.
  Two Ctrl+Backspace presses cut 0.4 s of H and 1 s of E. The two local trims
  appeared as one timeline region and playback showed 44/44 s. Restoring from the
  margin returned the project to 45.4 s with H still muted and both trims gone.
- Starting transcription in A and switching to D while it ran left six recognized
  words in A and none in D. The two occurrences remained independent.
- In the synthetic “Bienvenue” project we removed the first camera layer and
  requested just the camera. The review showed “1 en cache” and “Voix conservée”.
  After confirmation we navigated through Media and Edit. The camera returned
  and the audio track kept its ID. After Ctrl+D we removed the camera on the first
  copy and the voice on the second. Saving and reopening preserved the two words
  and a blue camera on the second copy only. Its pixels were present on frames
  14–23. The first voice measured 4935.744 RMS, the second and the tail measured
  zero. This uses synthetic cached layers. It does not test a long provider job.
- A fresh copy of the 2.5.0 project kept the 7.634367 s source and its
  2.07152–2.816336292682927 s trim. Typing “Fin” at the end added a 0.4 s hold.
  Both this MP4 and the independent layer MP4 matched W12 byte for byte.

| W14 export | Decoded picture | SHA-256 |
|---|---|---|
| Cursor | 912 × 720, 495 frames, 16.5 s | `2f51fe04245c230b4e3ed1f31ceb556048463624b5e9c0349a9ba64d1a3668a8` |
| Short webcam | 584 × 360, 132 frames, 4.4 s | `99a98a55e9f9a2b88f7531283d58066bb55bfa242b1582a280bfb8a0a794ba8f` |
| Layers | 320 × 180, 144 frames, 4.8 s | `f8b1fb251aba62ed21b167c72de4101b0ae284d6ebc88cbb36d7da6015771041` |
| 2.5.0 import | 1368 × 1080, 219 frames, 7.3 s | `93897c014b6d989ed0e7f6a3e15a742acb61ec6b86abae872925663eaac66f2e` |

### Windows checks after the cut

These checks use separate development executables. The release tag and ZIP still
contain the W14 behaviour.

- The media details fix in `139f988f8` passed 186 Windows tests, including a
  DirectWrite measurement across all 18 locales. Two optional checks were ignored
  and the hardware camera case was filtered out. Clippy passed. The executable
  (`6c2b2f4e779f9b97cce2ec9e1a6489cdf39a03bd4d9a903abe205e99aef45468`)
  showed “6 mots (en)” for A and “Aucune transcription” for P. “Ex. OpenScreen”
  fit at 1024 × 768. Clicking the action on P increased the clip count from 16
  to 17 and the duration from 155 to 165 s.
- The timing fix in `8f35ab65e` reproduced the late transition with a unit test
  before the fix. At 30 fps the subtraction `42 / 30 - 1` is slightly smaller than
  the camera timestamp `10 / 25`. The shared frame comparison now allows 1 ns of
  roundoff. An update 1 microsecond in the future still waits. All 584 compositor
  tests passed with no skips. With the new executable
  (`c5df69f8ff7750801fef52157dd9faa098942d658059fe63ebc59c1156273404`)
  we reopened a copy of the same project in the VM and exported at Source, 30 fps.
  Sampling the camera at (91%, 83%) on all 132 frames gave 30 without camera,
  12 red, 60 green and 30 without camera. On W14 the middle counts were 13 and 59.
  Visual review matched the decoded pixels. The corrected file has SHA-256
  `433b954f003ea977431e3897bf809a29f64c0b6952efcd8d6b90032af762d7b3`.
- [The hosted Windows build](https://github.com/getopenscreen/openscreen/actions/runs/50218057525)
  failed during offline Cargo metadata collection for the licence inventory.
  A build of the two executables had not downloaded `convert_case 0.6.0`.
  In a clean Cargo home, fetching the locked Windows workspace before the same
  offline command resolved all 200 packages. The integration workflow includes
  this change at `909b07cae`. The draft uses the verified local W14 ZIP.

After fetching into an empty Cargo home, we repackaged the original binaries
with Cargo in offline mode. All 244 files passed verification. The ZIP matched
W14 exactly.

### Keyboard, held clips and media choices

**On the frozen ZIP.** TR3-16 used a new 7.6 s insertion with 18 words after E.
Six consecutive Ctrl+Backspace presses inside it brought the programme to 49.8 s.
Dragging the left and right cut handles changed the duration to 48.3 and 49.9 s
respectively. Both gestures kept Transcript open. Restoring from the margin
recovered 52.6 s. Removing the inserted clip from the timeline yielded 45 s.
Undo restored all six clips, the full inserted script, its 18 word references
and the last picture of E.

TR3-03 covered dragging across a wrap, Shift+Right, replacing a selection with
accented words, undo, redo, copy and paste of “ Café”, Home and End with Ctrl.
Two presses of Ctrl+Space at a leading pause stopped playback immediately
and inserted two spaces as a synthetic word at 0–0.5 s. A clean project confirmed
that A detached from D. The two clips had seven and six references respectively.
The UI counted one new generation. No provider request was made.

**On integration only.** The following Windows executables were checked separately.

- `9a0d052f0` filters Ctrl+Space before Win32 translates it into text. The executable
  (`d817eed41568d9ec1dedc19205704253ba4d1fadf6c10225b91d66163b202322`)
  played to 3.8 s and paused with both occurrences still linked, six references
  each and no pending media. A second run with a letter selected preserved the
  selection. The two saved projects, compared after initial serialization without
  project metadata, had the same content hash. Typing “cafe tea” with ordinary
  space produced two words and one space. An additional hold containing just a
  space raised the counter from one to two, even though review ignores blank text.
- `9ea6300d5` keeps whitespace editable and excludes it from both media choices.
  In a new copy, the executable
  (`d7473e0d64b5785627aa593428cc0b0145d3a93154ea67e1f1f28a42bacd5b6f`)
  kept a 0.4 s blank hold with no pending work. Typing “Hello” in place changed
  the count to one at the same duration. Playback and pause preserved the content
  hash again. A regression test failed before this change and passed afterwards.
  Clippy, 335 standard tests across six crates and the three opt-in render checks
  passed on the host. The hardware camera check was filtered. The separate
  [14-case stdio run](rc3-mcp.md#additional-test-after-the-cut) covered local Whisper.

## Windows coverage and remaining work

The following is cumulative desktop coverage across W1–W14. Every earlier result
belongs to the build identified above. The open items also apply to W14. “Partial”
means that at least one substep is missing, even if an automated test for it passes.

| Cases | Status | Scope and remaining work |
|---|---|---|
| TR3-01–05 | Partial | Continuous sheet, clip selection, holds, seeking, scrolling, French text, splitters and edits across wraps exercised. Ctrl+Space failed on W14 and passed on integration. Repeat tooltips and keyboard selections at different scales. |
| TR3-06–11 | Partial | Character corrections, pauses, insertion, a shortfall, A/B replacement and an independent D exercised. Full caption style and playback permutations in both modes remain. |
| TR3-12–17 | Partial | Erase, retyping, restored words, repeated cuts, final pause, both clip ownership and gallery operations exercised. Both cut handles passed on H. Test sustained key repeat and every modifier on split and rejoined clips. |
| TR3-18–21 | Partial, input blocked | Null input, timer, meter, quiet-input error and capture cancellation exercised. Actual dictation, review, retry, cancellation during recognition and listening to the recorded take require a working input. The MCP WAV check only exercises file ingestion. |
| TR3-22–25 | Partial | Requests, independent layer choices, missing setup, camera-only reuse, local cached confirmation and error states exercised. No physical camera sample or comparison of all fallback sources. |
| TR3-26–28 | Live skipped | No provider spend authorized. [Offline job](#offline-background-job-on-the-frozen-windows-zip) verified navigation, cancel, retry, reorder, undo, delete and project switch while fitting cached audio. Remote cancellation, errors, billing and lip-sync remain unverified. |
| TR3-29–30 | Partial | Cache-only reuse, independent voice and camera restoration and silent holds exercised. Real facial motion, long loops, every model and cache transition remain open. |
| TR3-31–32 | Partial | Reopening and decoded MP4 comparisons covered legacy and native projects. The full composite with dictated audio and newly rendered avatar, both caption states and all edit boundaries remains open. |

The broader [desktop checklist](manual-e2e-checklist.md) is also partial. Untested
items include actual webcam and microphone hardware, system audio quality, multiple
displays, driver-specific hardware encoding, ARM64, clean-machine installation and
updates, low disk refusal, destructive project management, all themes and accessibility
combinations, the full annotation and effects matrix, GIF variations, chat providers
and a live third-party agent session. A separate [SDK client](rc3-mcp.md#sdk-client-and-independent-decode-checks) exercised both packaged stdio servers. The VM runs a headless hypervisor display.
A physical, visible cursor and live automatic zoom still need their own capture pass.
No stable promotion or launch approval follows from these checks.

## Offline background job on the frozen Windows ZIP

The VM used the extracted W14 ZIP, build `79b926b6`, with no provider key.
This exercises the actual speech fitting worker and desktop editor. It does
not measure network latency, remote cancellation, provider failures or cost.

Each run started from a fresh profile. The 200 s project had 20 independent
occurrences of silent footage C, named `part-01` through `part-20`. Each
occurrence had 12 requested words of 350 ms, starting at `0.1 + 0.8 × j`
seconds for `j = 0…11`. Number the words `Sample000` through `Sample239`
in the original order. Preload just the raw cache entry for each word
with a 300 ms, mono, signed 16-bit WAV at 16 kHz, peak 5100 and frequency
`330 + n` Hz for zero-based word index `n`. The QA profile used
`elevenlabs-v4-turbo`, automatic language and no voice reference.
Use the planner's raw path for each request and leave the fitted files absent.
The synthetic project and test cache archive had SHA-256
`b99d54eb61bdbb8acceab48c2ba36017c0888e79bc97975ac11b1eb4e8999dfd`.

| Run | Desktop action | Result from the UI and saved files |
|---|---|---|
| Navigation | Confirm 240 cache hits. Open Media, return to Edit and seek during fitting. | The spinner, phase and passage count were visible at 91/240 after 9 s. The playhead reached 1:29. All 240 passages were applied. No extra timeline pills appeared. |
| Cancel and resume | Cancel while fitting, save, record cache modification times, then retry. | A French cancellation notice explained that completed files stay cached. There were 124 fitted WAVs and zero applied tracks. Retry reused all 124 files with unchanged timestamps. |
| Reorder | During retry, drag the first clip to fourth place. Save, undo once, save, redo once and save. | Order stayed 02, 03, 04, 01, 05…20 across all three saves. Applied counts were 240, 0 and 240. All starts matched the owning clip's new time plus the original source offset. |
| Delete | Delete the second clip during fitting. Undo and redo the media application. | The editor reported that changed or deleted clips were skipped. The timeline stayed at 190 s and 19 clips. The 228 results attached only to the 19 surviving occurrences, 12 each. Undo left zero tracks. Redo restored 228 with no timing errors. |
| Switch | While fitting, open a separate five-clip project, wait, open its Transcript and save. | Cache count stopped at 99. Both projects had zero applied tracks. The second project retained its words, camera, order and linked duplicates. Six saved timestamps differed by less than 10⁻¹⁵ s. All other JSON values matched. |

The reordered project exported from the editor as 584 × 360 H.264 with AAC,
4,800 frames at 24 fps, 200 s, SHA-256
`25f3de5bc17303d3d8dfb0e40f7bb4c32e8129c3976d25f239940e0ef085f927`.
Decoding audio to mono 16 kHz showed the expected peak in all 240 passages.
A Hann window over 20…280 ms after each start, padded to a 16,000-point FFT,
gave first tones of 342, 354, 366 and 330 Hz in the first four clips.
The last word measured 569 Hz. The RMS over 420…700 ms after each start was
zero in all 240 gaps. These windows measure routing and placement only.

## Integration package at 0037f412

The [Windows workflow](https://github.com/getopenscreen/openscreen/actions/runs/50223857616)
completed successfully on `0037f41230a6a0b98ccff2431dd6de2d95f7f85e`.
The Actions archive digest matched GitHub. Its inner ZIP was 123,872,493 bytes,
SHA-256 `ce26cf3ecca084867928ec8802d9659c12936a54996d619a260f04c6ff264cfd`.
The guest checked the transfer and extracted 244 files. The GUI executable had
SHA-256 `a0b842f5cf4317dfcb5e75bd9e210c3369a9b567bf69840fdd303eac11059ead`.
This build contains fixes made after the cut. The shared version string alone
cannot identify the package.

- Both the host (14.42 s) and the VM (49.67 s) passed all 14 stdio cases,
  including local Whisper, real rendered exports and the blank draft. The
  Windows host's MCP-03 motion sequence had no near-repeated frames.
- In the French Transcript, Ctrl+Space twice played to 3.64 s and paused.
  Both linked copies kept six references, with no pending requests. A trailing
  space extended the project from 45.0 to 45.4 s without triggering a request.
  Typing “Hello” in that hold raised the count to one at the same duration.
- With B selected in Media at 1024 × 768, “Noms et termes” and the example
  fit together. Scrolling all the way to P and the Import action kept B's
  details in place. Dragging changed padding from 50% to 20% and radius from
  12 to 41 px. Two undo actions restored 50% and 12 px. Record displayed
  “Démarrer l’enregistrement” in full above a French explanation.
- An independent decode of the GUI camera export confirmed 30 frames without
  the test camera, 12 red, 60 green and 30 without it. Frame 41 at 1.367 s was
  red. Frame 42 at 1.400 s was green, confirmed visually and by pixel sampling.
  The MP4 had SHA-256
  `433b954f003ea977431e3897bf809a29f64c0b6952efcd8d6b90032af762d7b3`.

These targeted checks leave the hardware, live provider and wider desktop
omissions in the [coverage table](#windows-coverage-and-remaining-work) open.

### Caption-only correction with a linked duplicate

In a fresh copy we enabled Bold captions and selected just the middle letter
of “two” with Shift+Right. Typing “o” in Overtype yielded “One too three.”
in A. The caret remained between the two vowels. D still said “One two three.”
The saved word in A had `originalText: "two"`, with the same interval
1.516667–2.533333 s as D. The project still had no mute ranges or added audio
tracks. Turning Voice on then off took the pending counter from zero to one
and back. We reopened the project and exported it from the GUI twice.

We compared the captions at 1.8 s and 29.8 s by inspecting exported frames.
A showed “too” and D showed “two” over the same source frame and camera.
The two captions disappeared when disabled. Each MP4 lasted 45 s, with 1,350
frames at 30 fps. A third export from the original project provided the control.

| File | SHA-256 |
|---|---|
| Original MP4, captions off | `43c6e2f670e4a1df5e43df0400ff8ad86524414b3bba2c422c782d520b8166a8` |
| Edited MP4, captions off | `43c6e2f670e4a1df5e43df0400ff8ad86524414b3bba2c422c782d520b8166a8` |
| Edited MP4, captions on | `ca2a0533769b613cbb5668dd7f508cc59ef2f9bb7c32fe4439ab65cbef7c3fe8` |
| Decoded float32 PCM, all three | `352de1189154f839cd2d47cd78e28737e8bc1c47b6b80da8739dc4b5baa22403` |

### Caption placement at the picture edges

The French inspector offered all six anchors. Some anchor names, distance
labels and translation help remained in English. The horizontal slider was
hidden for the centre anchor and appeared for both sides.

Using the uncaptioned 584 × 360 export as a reference, we measured the plate
in decoded pixels. At 1.8 s with both top-left margins zero, it began at
(0, 0). For top-right placement, the UI displayed 10.0% and the saved value
was 9.99191%, giving 58.35 px. At 1.8, 12.88, 14.45 and 29.8 s the rightmost
column was x = 525, leaving 58 px even as the caption grew from 123 to
299 px. The GUI exports had the following SHA-256 values.

- Top left, zero margin `c6c869df9f687234c4befd56931d5ba7dc5f153543db45e532b2960e8ee4236c`.
- Top right, 10% margin `1c8a1067d83f64d5911e17afc2bdd85fd1fac0f9f28078a2ca843d1f06b14e95`.

### Version reporting after 0037f412

The frozen ZIP displayed 2.5.0 in the menu and About despite its 3.0.0-rc.1
file version. A separate failing source test exposed `0.1.0-round11` in
the shared C interface. The old update comparison also treated 3.0.0-rc.1
as equal to 3.0.0. The update feed and About link still used an earlier
repository.

On integration, `e29cd65edf7df32f81a4e61793cc7e9cc35b1395` reads the build
version, uses the current repository and compares release precedence including
RC numbers. In the VM the separate local executable, SHA-256
`ff8bb5b9a7740224ef261d04d185612b33166a5fb94dfff2183ee0aed3663914`,
showed 3.0.0-rc.1 in the expanded French menu and the About dialog. It
also displayed “Enregistrer le projet sous…” in French. Six targeted tests
passed after the fix. The standard six-crate host run passed 330 tests and
Clippy passed with warnings denied. The update check used simulated release
metadata for version ordering. No update was installed.

## Integration package at 81a4c470

The [Windows workflow](https://github.com/getopenscreen/openscreen/actions/runs/50227268224)
built commit `81a4c470a966111b92315eba98c6982a2dc5f0c7`. This is a separate
test build with the same version string as the frozen candidate. We verified
artifact 17196588935, extracted 244 files and matched the package in the VM.

| File | SHA-256 |
| --- | --- |
| Actions archive | `57ce8f471e02317dee64a0cc86b2c3419d97f0dd965835534382ba96932c576e` |
| Windows ZIP, 123,873,607 bytes | `3eb95bc471d1a6aefa47d066eb3d972f66acef6e1b63d28f295f5430a6cfc931` |
| Desktop executable | `eb8857694a4d09c3c90d194ea177cef0855b034c022d7d8e90a6374d35690c06` |
| Test harness from 0037f412 | `53f23ac0a9b5dddfc5f144c2b83b7e0bcd9e1924446bdfefe7c91250aafc1c05` |

- The PE product version, expanded menu, About, `openscreen-cli --version`,
  MCP initialization and `openscreen-mcp --help` reported `3.0.0-rc.1`.
  We saved diagnostics from the VM. The ZIP contained `settings-redacted.json`,
  `project-summary.json` and `diagnostics.json`, with the same `appVersion`.
  The standalone MCP executable does not accept a `--version` switch.
- In the French Transcript we toggled playback with Ctrl+Space twice.
  Both clips kept their shared asset and six word references apiece after
  saving. At the end, a normal space added 0.4 s without requesting a voice.
  Undo restored the previous timeline.
- We reopened the [edited duplicate](#caption-only-correction-with-a-linked-duplicate)
  and enabled captions. The resulting 1,350-frame MP4 matched the previous
  captioned export byte for byte, including “too” on A and “two” on D.
  The decoded audio matched the unedited project.
- A fresh camera export from the GUI again contained 30 frames without the
  camera, 12 red, 60 green and 30 without the camera. We inspected frames
  around 1.4 s and sampled all 132 frames. The first green frame was number
  42, counting from zero. The MP4 matched the 0037f412 result,
  `433b954f003ea977431e3897bf809a29f64c0b6952efcd8d6b90032af762d7b3`.
- The full packaged stdio suite, including local Whisper and the variable
  frame rate case, passed **14/14** on the host in 15.17 s and **14/14**
  in the VM in 57.05 s. Each MCP-03 export matched its 0037f412 control
  on the same machine. All 99 consecutive pairs showed motion.

| MCP-03 export | SHA-256 |
|---|---|
| Host | `47f3ae5ff73fef0474124715c20207276f66df11908ce7bf4d5eb3d8d2ee148f` |
| VM | `740052b996ed9282c78622fce4b976f032eeea8adb2903ca55ff5d46ec0b51d4` |

The [remaining Windows cases](#windows-coverage-and-remaining-work) still
apply. This run used synthetic test clips and local assets.

### Desktop reproduction of the audio offset

On 81a4c470 the VM opened a copy of the [two-occurrence WAV test](rc3-mcp.md#restoring-a-duplicated-take)
with captions off. We dragged across all three words on the first clip,
pressed Backspace, saved and clicked the first remaining voice marker
three times. In the saved project the first clip had three tracks, the
second still had one. The first clip's offsets matched the MCP reproduction.
The 20 s GUI exports had 600 frames, 584 × 360 at 30 fps. Both H.264
streams had SHA-256 `95fe826f06d7307cf41cf4be7f2e4f24c7cf0468f4a65c3c5de2d21d48413fc1`.
The original and restored PCM hashes matched the corresponding headless
results, including the first clip's offset error.

### 180° rotation and off-centre crop

We used [the 2.5.0 rotation cases](https://github.com/getopenscreen/openscreen/blob/v2.5.0/src/components/ai-edition/EditClipModal.test.tsx#L362)
and a 640 × 360 chart with an asymmetric counter. In the 81a4c470 ZIP we
rotated one occurrence, selected 4:3 and dragged right. The frame moved
to the right of the turned picture, but X still read 80 px. Applying the
crop wrote 0.245205 to the source X coordinate. The editor and exported
file both showed the opposite part of the picture.

On a local build from `efe3a1f95ec881a73814a0d5b166e2f84b99d1b0`, we
reopened that file in the VM. The overlay displayed the saved area at
X = 3 px and Apply was disabled. Dragging to the right edge now showed
X = 160 px and saved X = 0 in the unrotated source with width 0.75.
Reopening showed the same 160 px. Switching to 0° showed 0 px. Reset
and Cancel preserved the saved crop. Both playback and pause showed the
same side. The decoded MP4 showed the full upside-down counter at 4.5 s
and the upright, uncropped duplicate at 14.5 s. A new test failed on the
old origin and passed with the other three Edit Clip tests after the fix.

| File | SHA-256 |
| --- | --- |
| Local executable | `07ab762c8bb71f7cdb2ddcb4095ab29d88730de9022e7b90e5817013c3a257a5` |
| 81a4c470 MP4 | `7ab27b2701d5f36f279654641f778864670efe339fc6b55c1cda970d8f7fc7f6` |
| Corrected MP4 | `93edd5334aa03a7a652acf8667448233062073f9eab6e5d4824b666d3d2d9deb` |

## Integration package at 1720b0e4

On 18 December the [Windows workflow](https://github.com/getopenscreen/openscreen/actions/runs/50231532420)
produced artifact 17198008241 at `1720b0e49e1d934641b247f211079aa7c87897f2`.
The ZIP contains the audio restoration fix. It predates the separate
[Windows crop change](#180-rotation-and-off-centre-crop). The Windows host
and VM had identical archive and executable hashes, with 244 files each.

| File | SHA-256 |
| --- | --- |
| Actions archive | `505a77336386667a8cdbd9d513a53e9460937264c34a7aefc58ca9a36a2183d4` |
| Windows ZIP, 123,867,325 bytes | `41090827db7a9de5c1df95a7b10ef2bd6e8cffd36a304901afb03bf6d2408990` |
| Editor | `48d468409bea4f35f7e151c30110bd89199bfb83cc248aecf3ecb239e33654e6` |
| CLI | `756c954d6ec4e3c4391273ea064deac588dc52dde631b9229011343f2671f433` |
| MCP | `4c8deda544f2f9808d97de8b93abfc35ab8a34bb572b38589e587d7924c45a9d` |
| Stdio test harness | `02cd2d263d90446bdfa5a08f9d398327a8eccc0d1158a1187363a551ec983221` |

Both stdio suites passed 14/14 with local Whisper and the VM's variable
frame rate recording. The host took 13.38 s and the VM 44.69 s. The two
MCP-03 exports matched their respective 81a4c470 baselines. On the host the
[SDK take test](rc3-mcp.md#restoring-a-duplicated-take) matched the local
corrected MP4 and PCM exactly. With the new audio test, the earlier local
six-crate run passed 338 tests and the three opt-in render checks passed
separately. The hardware camera test was excluded.

In the Windows VM, I exported the original take from the editor, erased all
three words on the first clip with Backspace, exported again, then clicked
the three restore markers. After saving, closing and reopening the project,
the two independent tracks started at 1,750 and 11,750 ms. Both had zero
source offset. The erased ranges were gone. The third export was identical
to the first, down to the last byte. Each MP4 lasted 20 s at 584 × 360 and
30 fps. The 600 video frames were unchanged throughout. The restored audio
matched the reference from the headless test, including the duplicate.

| VM desktop output | SHA-256 |
| --- | --- |
| Original and restored MP4 | `34c237230127b71499badcf18354c33322238f86d90b3d8a480077027642895c` |
| MP4 after erasure | `58e0780a8a1e9b299863af63213cc28cb644f5261944415edcbdf1bfbd65823a` |
| H.264 stream in all three exports | `95fe826f06d7307cf41cf4be7f2e4f24c7cf0468f4a65c3c5de2d21d48413fc1` |
| Original and restored 48 kHz mono float32 PCM | `6964f0f54d679858bf4f1490276727abab2266f068a5bdcdd16263de7cbd0347` |
| PCM after erasure | `670fd0da5e35415109898cf7d1fd3fca3e229a2213b9eddc719241742b0ca757` |

## Integration package at e0134194

The [Windows workflow](https://github.com/getopenscreen/openscreen/actions/runs/50235090805)
built artifact 17199463913 from `e01341948f7446c668e502f61af61c9f3ff5593b`.
On 18 December we checked the outer digest, ZIP checksum, file count (244)
and the three executables on both host and VM. The Windows ZIP was
123,870,329 bytes. It is separate from the frozen draft.

| File | SHA-256 |
| --- | --- |
| Actions archive | `67a0cc7c9a6ad756649ce312cd6fb66803c6b4638626af8b50525fba01b7bf8a` |
| Windows ZIP | `4d4113076aa00478498df8f20fed0da298b2a0d2253a9f9e167f4efe5cc162ba` |
| Editor | `064aec73ba22f3b4b16ca3af7f510bde885811f5e7dc25ca57f2ffd2f15a8928` |
| CLI | `f5f6256e521a307dc949a678e9f9ae2015f895888638081fe197eef3e2bc8222` |
| MCP | `f10f1dc374223efb18422bb4276a96f2f393f06487562a32a086a3e4e36ead40` |

The [180° crop](#180-rotation-and-off-centre-crop) opened at 3 px.
Dragging to the right, applying, saving and reopening Edit clip displayed
160 px. Playback and pause showed the same inverted counter. The VM's
456 × 360, 600-frame MP4 matched the local corrected export byte for byte.
The 14 stdio tests passed on the host in 13.58 s and on the VM in 63.39 s.
The additional [MCP-15 check](rc3-mcp.md#speed-cuts-and-subtitle-timing)
subsequently exposed a subtitle timing regression on this ZIP.
This run did not repeat capture or paid synthesis.

## Integration package at db855c31

The [Windows workflow](https://github.com/getopenscreen/openscreen/actions/runs/50241432575)
built artifact `17202424126` from `db855c31e2b378cf02a50a62af91f0b00e990e10`.
It is separate from the frozen `rc.1` package and from the later local parity commits.

| File | SHA-256 |
| --- | --- |
| Windows ZIP (`passCI_DB85`) | `0f8e8be68b7a72dcff01efd5d0d11ec2c92d59b09a0f1a1e0ad8f1f1dcee09b2` |

- **Headless MCP16 and legacy voiceover replay (VM):** 16/16 stdio checks passed in 39.25 s
  with local Whisper and zero source mutations. `Legacy [120,180)` and `LegacyCut [45,105)`
  at 30 fps passed with 997 Hz voiceover at `-15.40 / -15.39 dBFS`, screen 440 Hz muted at
  `-140.37 / -152.03 dBFS`, and SRT/WebVTT SHA-256 digests identical to Linux.
- **Desktop visual and real-input parity sweep (Windows 11 LTSC 24H2 VM, 1024 × 768):**
  Verified floating HUD (`01_win_hud`), Dark and Light Studio (`02_win_editor_dark`,
  `03_win_editor_light`: official logo, `wallpaper11.jpg`, 18 wallpaper thumbnails, real
  cursor sprite on D3D11 stage, clip waveform, responsive compact top-bar buttons), V3
  continuous Transcript (`04_win_transcript_v3`), French Editor and Record mode
  (`05_win_editor_fr`, `06_win_record_fr`: `"Démarrer l'enregistrement"` unclipped, equal
  mode tabs — closes `etienne-12`), and 16-card Media grid vertical scroll
  (`07_win_media16_top`, `08_win_media16_scrolled`: clean scroll clipping with no timeline
  overlap — closes `etienne-11`).
- **Defect caught on `db855c31` and fixed locally:** `01_win_hud` showed a console window
  behind the floating HUD because `crates/openscreen-win/src/main.rs` omitted
  `#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]`. Added
  the release GUI subsystem attribute with `AttachConsole(ATTACH_PARENT_PROCESS)` on
  `--smoke-offscreen`, and verified `cargo clippy --all-targets -- -D warnings`, `openscreen-app`
  FFI tests, `openscreen-core` `audio_live` (5/5), `openscreen-win`
  `muted_recording_stays_silent`, and RTL `--smoke-offscreen --locale ar`.
- **Skipped:** physical webcam/microphone capture (VM lacks hardware devices), live paid
  cloud generation (`allowPaid=false`), and full release-candidate re-qualification on a fresh
  CI build containing the post-`db855c31` fixes.

## Integration package at 6c0d19ab (Wave 3 filmed visual verification)

An exhaustive filmed real-input Computer-Use audit on CI build
[50266075806](https://github.com/getopenscreen/openscreen/actions/runs/50266075806) (`d5f3399c9`,
`425.5 s`, `157` inspected PNGs) verified the `977deef10` no-console HUD fix and surfaced 12
visual/UX parity defects (`P0-1` Annotation inspector stub, `P1-2..5`, `P2-6..12`). Commit
`0ed3eeb45` resolved all 12 defects (`cargo clippy --all-targets -- -D warnings` 0 warnings,
`190` lib + `12` wiring tests passing), and [Windows workflow
50282634671](https://github.com/getopenscreen/openscreen/actions/runs/50282634671) built the
packaged ZIP from `6c0d19abaad83efe5de23b84b9aa1a67aaeb944f`. It is separate from the frozen
`rc.1` (`79b926b6`) package.

| File | SHA-256 |
| --- | --- |
| Windows ZIP (`passCI_6C0D`) | `7d45c7b94dd2617c7d0e355ae3c23cb9a62d34a7b59f9fc6c53e42238d5b4b8f` |
| `openscreen-win.exe` | `a92ce173032bfb707230dd41f71cc6b93d99acb43f9125ea2c42431ef654b8b0` |

- **Filmed real-OS verification (`windows-qa`, 1024 × 768, `96.70 s` H.264, `33/33` PNGs
  inspected):** **13/13 PASS (0 P0/P1/P2 failures)**:
  - HUD launches with zero console window (`977deef10`), displays `v3.0.0-rc.1` in Device
    settings, and clamps inside monitor bounds after vertical drag (`x=760`) -> horizontal toggle.
  - Full Annotation inspector (`Text | Arrow | Blur | Image`) renders live `Text` (font sizes,
    colors, `Dark`/`Light` plate, animation), `Arrow` (8 directions, colors, thickness), `Blur`
    (`Smooth`/`Mosaic`, `Rectangle`/`Oval`), and `Image` (`Upload image`) with red `Delete`.
  - Zoom inspector restores 4th `3.5×` preset; `S`/`T`/`A` auto-select newly created pills;
    multi-clip chooser renders unclipped `0:00.0–0:08.0` / `0:08.0–0:14.0`; `V` opens Transcript
    with zero leaked `'v'`; Wordmark shows emerald keyboard focus ring & `"Save project as..."`;
    `Window` frame `Dark` theme draws dark titlebar chrome; Open Project lists `--projects-dir`;
    empty `New project` disables top-bar `Export`.
  - Chat panel separates onboarding from composer with zero overlap (`P3` polish note: ~11 px of
    the green CTA pill bottom padding sits below the initial `1024×768` scroll fold until
    scrolled).
- **Skipped (`Partial / Hold RC`):** physical webcam/microphone/NVENC capture, NSIS installer
  and in-place updater checks, and paid cloud generation (`allowPaid=false`).

## Integration package at e25d7b5b7 (P3 polish + real Windows hardware pass)

Commit `e25d7b5b7af320a96bd79e5c2b63e332538f99af` closed the remaining P3 polish across all three
platforms (`190/190` Windows lib tests + 0 clippy warnings), and [Windows workflow
50311356541](https://github.com/getopenscreen/openscreen/actions/runs/50311356541) built the
packaged ZIP.

| File | SHA-256 |
| --- | --- |
| Windows ZIP (`e25d7b5b7`) | `6d94326eba0918799c247fce2a1f98e2d2bd6d06dfcb2290554128e12a0b9923` |
| `openscreen-win.exe` | `c723c20899f265547f04f7b44234b51353ad2a9c1bc94bc25f05636545a52a52` |
| `wgc-capture.exe` | `a2699ac357c0e0513d2ad10f0c7f6d79760d51388f5f6e8c82c7c5b3c78d38d7` |
| `openscreen-cli.exe` | `4206235a824e89a38438f6dd95c1fb8434ff03f948eacddf2cba7c311a3d5222` |

- **P3 visual re-verification (`windows-qa`, 1024 × 768 / 1024 × 720 work area):** Opening the
  Chat sidebar at initial scroll (`002_02_chat_1024x768_p3.png`) renders the entire green
  `"Set up a provider →"` CTA button 100% above the fold with zero clipping and zero overlap.
- **Physical hardware pass (Windows 11 primary PC: NVIDIA GeForce RTX 4070 Ti, Logitech
  StreamCam, Logitech PRO X Wireless; isolated `E:\` workdir, all captured takes deleted
  immediately after probing):**
  - `openscreen-win.exe --smoke-offscreen`: RTX 4070 Ti D3D11/D2D/DirectWrite
    `usedWarpFallback: false`, `zeroCopyValid: true`, exit 0.
  - `wgc-capture.exe` take #1 (RTX 4070 Ti + Logitech StreamCam 1080p30 + Logitech PRO X mic +
    WASAPI loopback): `sameAdapter: true`, `dxgiZeroCopy: true`, `videoEncoderRuntime: "hardware"`,
    `gpu_bridge_contended=0`, `readFailures=0`; `screen_hw.mp4` (`1920×1080@59.99 fps`, `2.46 s`,
    H.264 High + 44.1 kHz AAC) and `cam_hw.mp4` (`1920×1080@29.98 fps`, `2.47 s`, H.264 High)
    synced within `0.01 s` (<1 frame), both decoded exit 0 and deleted immediately.
  - `wgc-capture.exe` take #2 (`Microphone (Logitech StreamCam)`, `48 kHz` stereo -> AAC):
    `WGC_MIC_EXIT=0`, `ebur128` `I: -64.4 LUFS`, `Peak: -54.3 dBFS` (real physical mic acoustic
    floor), deleted immediately.
  - `openscreen-cli.exe export` (1080p60): `[pipeline] video encoder: h264_nvenc (D3D11 textures,
    zero-copy)`, `usedCpuFallback: false`, **`232.66 fps`** (`240 frames` in `1.03 s`,
    `5,672,576 B`), decode exit 0, `I: -15.8 LUFS`, `Peak: -13.8 dBFS`.
  - `openscreen-mcp.exe transcribeFile` (`ggml-small-q8_0.bin`, `4.61 s` SAPI speech WAV):
    **`1.17 s` wall (`3.94× RT`)** including cold model load, word-level timestamps verified.
- **Skipped (`Partial / Hold RC`):** NSIS installer and in-place updater checks, interactive
  desktop UI camera take, and paid cloud generation (`allowPaid=false`).

## Integration packages at e25d7b5b7 & b9b2fe305 (Autonomous Updates, Diagnostics, Export Cancel & Deep Parity)

- **Live GUI Update Check, Diagnostics & Export Cancel (`windows-qa` 1024×768, real OS input via Rusuban on `e25d7b5b7` `c723c208…`):**
  - **Local-feed `Check for Updates` (`OPENSCREEN_UPDATE_URL=http://127.0.0.1:8766/latest` -> `v9.9.9`):** **PASS.** Green toast banner `Update available: v9.9.9 (current v3.0.0-rc.1)`, blue header update button, `Update to v9.9.9` row in Wordmark menu, graceful quit triggered zero auto-install and preserved `openscreen-win.exe` SHA-256.
  - **Live `Save Diagnostics` ZIP:** **PASS.** Native Save As wrote valid `1,440 B` archive (`zipfile.testzip() == None`, 3 entries: `diagnostics.json` with `onnxReady: true`, `settings-redacted.json` with `mcpTokenRedacted: "<redacted>"`, `project-summary.json`), **0 secret leaks**. Toast basename shortened in `b9b2fe305` so long paths fit cleanly inside the 1024×768 banner pill.
  - **Live Export Cancel mid-render (`manual-e2e-checklist.md:861`):** **PASS.** Started 1080p60 MP4 export targeting seeded sentinel `existing_target.mp4` (`67a97ea6…`), clicked `Cancel` at `6%` (`Frame 43 of 720`): sentinel SHA-256 preserved byte-for-byte, `0` `.openscreen-*.partial.*` files left, modal reset to idle `MP4/1080p/60`, and in-dialog 720p30 retry saved valid 12.00 s `4.6 MB` MP4 (`668c9ff3…`, FFmpeg decode exit 0).
- **Autonomous E2E + Deep Parity on `b9b2fe305` ([Windows CI 50322117509](https://github.com/getopenscreen/openscreen/actions/runs/50322117509), RTX 4070 Ti `h264_nvenc` D3D11 zero-copy): 5/5 PASS:**

| File (`b9b2fe305`) | SHA-256 |
| --- | --- |
| Windows ZIP (`b9b2fe305`) | `c9056e9fd8a52b67b1def90be1a8e4e5776648b1f64a11c71eefb8a7f92df0e7` |
| `openscreen-win.exe` | `454f023d6a37dfb1c8b2f83bdbdbaf55fe76d4e212559d9bab423caf9c00a813` |
| `openscreen-cli.exe` | `9b3f860aca4d22c86ca42b397e0b5c99dc5cee2c208c5ec5fc071578ce5d0dd4` |

  - **Speed + Trim + GIF + HTTP MCP (`e25d7b5b7`):** `h264_nvenc` `307.93 fps`, `210/210` packets (`0.0 ms` A/V delta, `0` `atempo` silence holes, `-15.9 LUFS` / `-12.6 dBFS`), 7 s colour-rich GIF (`0.741 s`, 105 frames, decode exit 0), HTTP MCP unauth `401` / auth `35` tools.
  - **Deep Parity (`b9b2fe305`, 5/5 `allPass: true`):** MCP-15 2× speed + trim SRT/WebVTT (`0.25–0.75 s`, `3.00–4.50 s`, `180/180` packets, embedded captions MAD `0.284/0.324` vs `0.003` gap); `16×` max speed (`68/68` packets, `0` silence holes); Glass Lens + Mouse Clicks with speed-region timing fix (`0.50 s: -29.81 dBFS`, old raw `1.1 s: -120.0 dBFS`, post-trim+speed `2.00 s: -29.71 dBFS`, `cursorShow:false: -120.0 dBFS`); imported audio bed (`-55.90 → -39.09 dBFS` fade-in, muted `-120.0 dBFS`); AI Camera Background ONNX Cutout (`60/60` frames, 0 errors).
- **Still open (`Partial / Hold RC`):** NSIS installer + in-place updater architecture (`build.yml` still excludes `v3.0.0-rc.*`), interactive GUI physical camera take, and paid cloud generation (`allowPaid=false`).

## Integration packages at 3770e8317 & c593bc0c1 (NSIS Installer, Self-Updater, MCP Notice, Live `fal.ai` TR3-26..28 & `ui-spec` SSOT)

- **Controlled Live Paid `fal.ai` Test (`TR3-26..28`, `allowPaid=true`, `b9b2fe305` `openscreen-mcp.exe` + `openscreen-cli.exe`):** **PASS.** Synthetic 12 s SAPI speech fixture (zero personal media): unpaid `generateNarration` refused (`GATE_REFUSAL_OK`) -> `reviewNarration` (`reviewId: 5acb32ce6ab7552e`, `"Paid fal.ai · Voice × 1 · 1 clone (clip)"`) -> live `generateNarration(allowPaid: true)` completed in `16.6 s` (`voicePassages: 1`) -> `openscreen-cli export` (`h264_nvenc` D3D11 zero-copy): `13.4 s` (`402 frames @ 30 fps`) in `1.59 s` (`253.3 fps`), `12,741,518 B`, decode exit 0, `Integrated loudness: -16.0 LUFS`. Temp media deleted immediately.
- **Native NSIS Installer, Self-Updater & MCP Update Notice ([Windows CI 50394296865](https://github.com/getopenscreen/openscreen/actions/runs/50394296865), `3770e8317`): 100% PASS:**

| Artifact (`3770e8317`) | Size | SHA-256 |
| --- | --- | --- |
| `Openscreen.Setup.3.0.0-rc.1-x64.exe` | 80.62 MB | `f05dbbd16d9824f22f243bad8324dff55f229a75edcdcb8940a782198062606d` |
| `OpenScreen-3-Windows-x64.zip` | 118.32 MB | `c5f40a7cf6be502788b998f211e19a5bf1473968778c107fe8ea2f5996e1246f` |

  - Silent per-user NSIS install (`/S /CURRENTUSER /D=E:\os3-nsis-verify`, zero UAC prompt): installed `openscreen-win.exe`, `openscreen-cli.exe`, `openscreen-mcp.exe`, `Uninstall OpenScreen.exe`, and wrote canonical `HKCU\Software\5b412b41-8d8b-5faf-b557-de4fe681e5fc\InstallLocation`.
  - Live `openscreen-win.exe` loopback `latest-v3.json` (`9.9.9`) self-updater: background-downloaded & SHA-256-verified `Openscreen.Setup.3.0.0-rc.1-x64.exe` into `%LOCALAPPDATA%\openscreen-updater\9.9.9\`, **did NOT launch installer on clean quit (`WIN_NO_INSTALL_ON_QUIT_OK`)**; silent uninstall cleanly removed binaries and `HKCU` key.
  - Standalone `openscreen-mcp.exe` stdio `initialize`: prepended `"OpenScreen 9.9.9 is available; this is 3.0.0-rc.1..."` on `nsis` channel and suppressed it on `store` and `dev`.
  - Deterministic `ui-spec` SSOT parity & EN/FR geometry test (`crates/openscreen-win/tests/ui_spec_parity.rs`): passed in `0.43 s` (`2 P0`, `9 P1` tracked in `known_ui_parity_gaps()`).
- **Still open (`Partial / Hold RC`):** close remaining tracked `ui-spec` P0/P1 parity gaps (`notes.toolbar`, `notes.teleprompter_scroll`, GIF FPS alignment, topbar/HUD update placement) and interactive GUI click-to-upgrade NSIS take.

## Integration packages at 15c9c8b59 & e4135485d (100% UI ISO Live Computer-Use Visual Audit & Re-Verification)

- **Baseline Audit (`15c9c8b59` / `b4c7cc105`, [Windows CI 50413623796](https://github.com/getopenscreen/openscreen/actions/runs/50413623796), `windows-qa` VM `1440×900` + `1024×768`, loopback update feed `v3.9.9`, `OPENSCREEN_DISABLE_CONTENT_PROTECTION=1`, `allowPaid=false`):**
  - Verified all 8 canonical `ui-spec` surfaces against v2.5.0 visual references (`OpenScreen-3-Windows-x64.zip` SHA-256 `bcf2e09eae14343e9028fc3e007c0e19285827d5f4acd9eae3fd55f00c901662`, `openscreen-win.exe` SHA-256 `f2d3447b746604108c1a20a738cd166f19fed65081e8ab55c6b7e73a9569edad`, 244/244 deployed files hash-verified).
  - Uncovered **6 actionable defects**: (1) **P0 crash** in Export → GIF on `640×360` (`<1280px`) sources (`dialogs_layout.rs:318` panicking on `&choices[2]` inside `WndProc`), (2) **P1** Add Audio popover icons overlapping `"Import Audio File"` / `"Record Voiceover"`, (3) **P1** Edit Clip multi-clip switcher labels clipping past both pill edges, (4) **P1** `Avatar Script Studio` modal unreachable via GUI clicks, (5) **P2** HUD Notes icon stuck green after closing Notes via `×`, (6) **P2** duplicate `[Open] [Open]` buttons in Open Project, untranslated FR `"Update to v3.9.9"`, and Wordmark `Quit` clipped at `1024×768` when Language accordion expanded.
- **Converged Post-Fix Package ([Windows CI 50473197456](https://github.com/getopenscreen/openscreen/actions/runs/50473197456), `e4135485d`, 197 `openscreen-win` + `ui_spec_parity` tests & clippy `-D warnings` GREEN): 6/6 Targeted Visual Re-Verification PASS (0 remaining actionable defects):**

| Artifact (`e4135485d`) | SHA-256 |
| --- | --- |
| `OpenScreen-3-Windows-x64.zip` | `569d3321ec96291f76d553257bf5b4cd09593b2448fbc3d6bad082c518349738` |
| `Openscreen.Setup.3.0.0-rc.1-x64.exe` | `54ef8bd5e955181cc20d41a759e9861f83a0a73c88c26b55f5d81a6251cbcff4` |
| `openscreen-win.exe` | `aec10666b5791bd72f371c837da741b96c4f218468b132970d97436f814b24c1` |

  - Verified live on `windows-qa`: Export → GIF on `640×360` renders zero crash (`Original 640×360`, `Small 480×270`, canonical `15/20/25/30` FPS, `Loop GIF`); Add Audio popover icons cleanly padded left of labels; Edit Clip multi-clip switcher pills ellipsize cleanly (`1. Screen + Camera Ta…`); AI Settings → Voice & Lip-Sync `Avatar Script Studio…` button opens full `Avatar Script Timeline` modal cleanly; closing Speaker Notes via `×` resets HUD Notes icon to inactive; Open Project shows `[Open] [Current]`; FR loopback update shows `"Mettre à jour v3.9.9"` unclipped; and `1024×720` Wordmark menu keeps `× Quitter` inside window bounds with Language expanded.
  - VM cleaned (`PROCS=0`, temp scripts removed, `pass14`/`passCI2928` untouched, Rusuban lease released & probed `FREE`).
- **Environment / Scope Boundary (`Partial / Hold RC`):** `windows-qa` VM has no camera (`No camera found`), and `allowPaid=false`. Real physical hardware (RTX 4070 Ti + Logitech StreamCam + PRO X + live `fal.ai`) was verified separately at `e25d7b5b7`/`b9b2fe305`.
