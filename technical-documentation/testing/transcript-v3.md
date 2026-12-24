# Transcript V3 — Computer Use release checks

This is part of the [desktop release checklist](manual-e2e-checklist.md#transcript-and-captions).
Read the [latest offline results](rc3-mcp.md#release-retest-79b926b6) alongside the
[Windows](rc3-windows.md), [Mac](rc3-macos.md) and [Linux](rc3-linux.md) desktop logs.
Run each case against the **packaged native RC** on the Windows VM, the Mac and the Vivo Linux desktop.
Use real pointer and keyboard input, screenshots, playback and exported files. Record the version,
commit, artifact hash, OS, display scale, available devices and evidence for each machine.
A build, a scripted model test or a screenshot of an unopened panel leaves the relevant case untested.

Use **2.5.0** on a separate copy to compare existing capture, clip manipulation, playback, caption
layout and export. The [specification](../engineering/transcript-v3.md) decides what the panel does.
The three systems expose the same controls and the same results. Record any difference as a defect.
Never infer one platform's result from another. Key names below follow Windows and Linux.

The `TS` cases replace `TR3-01` to `TR3-32`, which described the earlier panel. Older logs keep
the `TR3` names.

## Prepare a disposable project

1. Use a separate test profile and copies of media cleared for testing. Keep any existing user files,
   credentials and preferences untouched. Prepare the local Whisper model while online. Disable
   music, system audio and unrelated effects for the first audio checks.
2. Film a moving clock or a counter so a freeze, a skipped frame range and a moving picture are
   easy to distinguish. Arrange **A** with voice and camera, **B** with voice only, **C** with
   ten seconds of silent footage, **D** as a duplicate of A, and **E** with a camera and no
   speech. In A say “one two three”, pause for at least three seconds, then say “four five six”.
   Leave some lead-in and tail silence. Use different speech in B. Include at least one camera
   take longer than the passage to animate.
3. Transcribe the spoken clips, check the actual words and save an untouched copy. Record clip
   order, source durations, total playback duration and a few anchor frames before editing. Start
   independent cases from this copy. Also keep a separate 2.5.0 project with captions, a cut and imported audio.
4. Writing, cuts, insertions and every review page need no provider credits. **[Live]** steps
   need media cleared for upload, a configured provider and approved spend. Otherwise stop at the
   summary and mark the paid remainder skipped. Keep API keys, personal footage and unrelated
   desktop content out of evidence.

### Check missing audio metadata on Windows

Use two disposable copies of older projects without audio information on their video
assets. Give the first a video with **no audio stream** and the second a recording with
speech. A silent audio track is a different case. Confirm the stream layout with FFmpeg.

1. With an empty test profile, request transcription on the first clip. Expect a clear
   missing-audio message before any speech model download. Check English and French.
2. With the local model available, transcribe the second. Its words must appear even
   though the project had no audio metadata. Check that the first project is untouched.

### Verify the delivered build

- [ ] Read the package version and hash before launch. Open the application menu
  and About. Check the same full version including the RC suffix in the UI,
  copied version info where available, diagnostics, CLI and MCP initialize
  responses. Use the actual build revision to distinguish packages created with
  the same version string. Verify that a stable 2.5 release is never offered as an
  upgrade to a 3.0 RC. Check upgrade ordering with test metadata only.
- [ ] Click the left and right padding of each inactive top bar tab in French
  and English. Repeat at a narrow width, where icons can replace labels.
  Check Undo, Redo, presets and Export right inside their edges as well.
  Verify that the recording action and its explanation fit on screen.
- [ ] With at least 16 clips, choose a media item and scroll the grid to the last
  card and Import. Return to Edit and drag the padding and radius sliders in both
  directions. Undo once per drag. Verify both numeric values and picture.

## Write

- [ ] **TS-01 Panel.** Open **Edit → Transcript** with A–E on the timeline. Expect one continuous
  text using the full width, a paragraph break between filmed clips, and a footer with **⋯**,
  **Record** and **Generate…**. No timestamps, clip numbers, dots, margin markers or mode switch.
  Repeat in French and English, at the smallest window size and at a scaled display.
- [ ] **TS-02 Correct a caption.** Select the middle letter “w” of “two” in A and type “o”. Expect
  “too”, the caret after the new letter, captions updated during typing, the recorded voice
  unchanged and the word in D still “two”.
- [ ] **TS-03 Type in time.** Type a word shorter than the pause in A. The next word stays.
  The pause shows as a blank as wide as its length, also after « Restore originals ». Click
  anywhere in it: the caret and the playhead go to that instant, `Left` and `Right` move by a
  letter, and a selection inside it is one unbroken highlight. Erase the last letter of a word said fast,
  type it again: the word, its curve and the clips are exactly as before.
  Continue past the pause: a clip opens there by itself, the typing goes on in it, and no
  following word is lost. Delete a letter then type it again: nothing changes, punctuation
  included. Delete a word and type a longer one. Add a word between two touching words and at the
  very end. Press `Space` several times in a pause, then in front of a word. Empty the clip that
  opened: it goes away.
- [ ] **TS-04 Delete.** Use `Backspace` and `Delete` for one character, then `Ctrl+Backspace` and
  `Ctrl+Delete` (`Option` on Mac) for one word. The place stays blank and selectable, the voice
  still plays and no cut appears. Hold `Backspace` past the last letter. It must never cut footage.
- [ ] **TS-05 Playhead and caret.** They are one line. Click a word: the playhead follows. Scrub
  over words, blanks and an insertion: the line in the text is at the exact time, and does not
  move on release. Do it again with a range selected: the range stays.
- [ ] **TS-06 Undo.** After TS-02 to TS-04 press `Ctrl+Z` (`⌘Z`) until the project is back to
  its first state, then redo. Each step reverts what one gesture did, on the timeline and in
  the captions too.

## Insert and cut

- [ ] **TS-07 Insert a clip.** Right-click inside A and choose **Insert clip**, then type a
  sentence. A held picture appears at that point with its own colour, the text gets a discreet
  continuous background, and later clips move by its duration. Click elsewhere, come back to the
  end of the insertion and add words, then delete one. The same clip grows and shrinks. Repeat
  at the start and at the end of the project.
- [ ] **TS-08 Remove an insertion.** Right-click filmed text. Only **Insert clip** is offered.
  Right-click the insertion and choose **Delete inserted clip**. Undo brings back text and clip.
  Right-click again after the undo, press `Escape`, and check that the application is still open.
- [ ] **TS-09 Cut.** Select from the end of A to the start of B and use the cut command. The text
  stays, struck through, with one trash icon, and the timeline shows one red pill. Clicking the
  struck text restores nothing. Move the caret and use `Backspace` across the cut. It stays.
- [ ] **TS-10 Undo a cut.** Click its trash icon. The text, the picture and the sound return and
  the pill disappears. Repeat with `Ctrl+Z`. Cut the whole project, then restore it.
- [ ] **TS-11 Copies stay independent.** Edit, cut and insert in D, then reorder it. A keeps its
  own words, cuts and sound.
- [ ] **TS-12 Audio curve.** A, B and a passage with a generated voice show their real waveform.
  Type in the silence of C. Dots replace the curve under the new words only, never under a
  silence. Erase a recorded word: flat dots replace its curve. Undo. The real curve is back. Dots are absent from the exported video.

## Prepare and review

Everything in this section is free until the green button of the summary is pressed. Read
**Paid fal.ai** in the summary as a stop sign.

- [ ] **TS-13 Simple mode.** After typing, open **Generate…**. Both switches are on and the
  summary counts the passages and their duration. Turn **Generate voices** off. The camera
  switch turns off and locks. **Cancel** leaves the project unchanged.
- [ ] **TS-14 Advanced control.** Open it from the summary. The text is read-only, underlined in
  orange for the voice, violet for the camera and blue when prepared. A cut has no trash icon.
  The window height follows a short text. With 150 words or more the text scrolls and the three
  buttons and **Back to summary** stay reachable.
- [ ] **TS-15 Passage menu.** Click a word, then drag over a few. The selection takes whole words.
  The menu opens next to it, never over it, and the text underneath does not show through.
  Repeat on the first and last lines, at the smallest window size and after scrolling. `Escape`
  closes the menu first, then the page.
- [ ] **TS-16 Passage choices.** Choose **Remove voice**. The camera switches to **Remove** and
  locks. Undo with `Ctrl+Z`. Select a prepared and an untouched passage together. No choice is
  preselected and only the row you set changes. The camera row alone keeps the voice.
- [ ] **TS-17 Three strategies.** Each global button updates the underlines at once. Compare
  its summary with the matching pair of switches. Passage counts and durations are equal.
- [ ] **TS-18 Back to the summary.** The switches are replaced by **Edit advanced choices** and
  **Return to simple mode…**. Cancel, correct one word, reopen. Only that passage loses its
  choice. Returning to simple mode asks for confirmation and brings back both switches.
- [ ] **TS-19 Remove without generating.** With both switches off, apply. No provider call is
  made, mismatched voices and cameras leave playback, and one undo restores them.
- [ ] **TS-20 Missing setup.** With an isolated profile and no provider key, the summary explains
  what is missing and its button opens the settings. Closing them returns to the summary.

## Generate and restore

- [ ] **TS-21 Offline rehearsal.** Use a fresh profile without provider credentials and the
  [synthetic 240-passage fixture](rc3-windows.md#offline-background-job-on-the-frozen-windows-zip).
  The review must show cached work only. During the job navigate, seek, cancel and retry.
  Reorder one clip and delete another. Late results never reach a deleted clip or another
  project, and one undo removes the applied media only.
- [ ] **TS-22 [Live] Generate.** On two short passages compare the summary with the requests.
  Confirm once. Progress stays visible, the text is locked and the rest of the editor remains
  usable. Afterwards the voice says the text, the lips follow, the curve is real and the passage
  has no underline. A second **Generate…** has nothing left for them.
- [ ] **TS-34 [Live] Camera in a pause.** In one filmed clip erase a word between two corrected
  phrases, leaving less than 5 s. The summary counts one camera request, pause included. Afterwards
  the face stays, at rest, without a jump. With more than 5 s, or before a clip without a camera,
  it leaves right after the last word with the layout transition, in preview and export.
- [ ] **TS-23 [Live] Cancel and fail.** Cancel one job and break the connection during another.
  Expect a readable message, an untouched project and a working retry. Check the bill with
  the provider, never from the editor. Before using an account run
  `cargo test --locked -p openscreen-app --lib fal_` from `crates/`.
- [ ] **TS-24 Restore originals.** The command sits in **⋯**, never in the right-click menu.
  Cancel leaves everything intact. Confirm, and check the first words, sound, camera and
  durations. Imported music and other settings remain. One undo brings the edited script back.
  Repeat after saving and reopening.

## Reopen and export

- [ ] **TS-25** Save a project containing a corrected word, a cut across two clips, an insertion
  and, when available, generated media. Quit fully and reopen. Compare the words, the
  struck text, the inserted background, the curves, the duration and the preview. Open the
  disposable 2.5.0 project and check its cuts, captions and imported audio.
- [ ] **TS-26** Export that project to MP4 with captions. Compare the decoded duration, sound,
  held frames, camera and caption timing on both sides of each edit with playback. The cut
  passage is absent. Undo the cut, turn captions off, export again and check both differences.
  Run the [16× fixture](#additional-checks-outside-the-automated-cases) through
  the desktop exporter at 24 fps. Check that the progress indicator uses 72 output
  frames. Compare the total with the decoded output, then repeat with a trim.
  The counter must account for both the speed change and the removed interval.
  On Windows, switch to a clip whose recorded webcam ends before its screen video.
  Seek in the remaining screen footage, then switch away and back. Where the source
  uses a final-frame hold, check that the camera shows its last frame. A stale
  image from the other clip or the first frame of the camera is a failure.
  Play to the end of the last clip, seek to the beginning and compare the picture
  with the expected source. Repeat with a typed insertion at the end.
- [ ] **TS-27 Only your voice.** Record with the microphone and the system sound on while a
  video speaks on the computer. The transcript holds your words and none of the video's. Repeat
  with the microphone off: no transcript, and the panel says so. Import a spoken audio file on
  the timeline: it adds no text. Delete the take from the recordings: its `-voice.wav` and
  `-system.wav` go with it.
- [ ] **TS-28 Two curves.** On that take the voice stands up and the other sounds hang below it,
  lighter. Import music: it joins the lower curve where it plays. Generate a voice on an
  inserted clip: its curve is clearly visible. An older take keeps a single curve.
- [ ] **TS-29 Record like typing.** Click in a blank and choose **Record**. The level moves and the
  video runs without its sound. Speak past the blank: the picture stops in front of the next word,
  and the rest of the voice gets its own clip there. No following word is lost. The words appear
  at the time they were spoken, with a real curve, and the voice is continuous across the join.
  Repeat with a very quiet microphone. One undo removes the take.
- [ ] **TS-30 Record an inserted clip or a selection.** Right-click a spoken word, choose **Insert
  clip**, record and choose **Finish**. Only then does the voice get its own clip on a still frame,
  no filmed word is lost and imported music placed later moves with the picture. Record over a
  selection: only that passage is replaced. Then record at the caret inside a clip that already
  has text: as when typing, the text around it stays and the clip grows.
- [ ] **TS-31 Shortcut and cancel.** From another tab press `V` with the timeline focused. The
  Transcript tab opens and records. `Esc` cancels and leaves no file or edit. In the text, `V`
  types a letter. Deny the microphone, then unplug it during a take: the panel says what happened.
- [ ] **TS-33 Same take on every system.** On Windows, macOS and Linux: `Enter`, `Space` and `V`
      finish a take, `Esc` cancels it, any other key waits. Leaving the tab finishes it. The
      microphone chosen in the recorder is used. A muted microphone adds nothing and says so. The
      WAV file is in the recordings folder.
- [ ] **TS-32 Older voice-overs.** Open a 2.5 project with a voice-over. It is heard, there is no
  pill on the timeline, and **⋯** offers to delete the voice added at its start time. Delete it,
  then undo. Imported music and effects keep their pills.

**Mac editor windows.** Keep a saved project open. Use the close icon and
Cancel in Export before rendering and after a completed export. Open and
close Settings, Open Project, Manage Recordings, Shortcuts and Edit Clip.
Check the editor stays open and can still play. Try both choosing a project
from the list and browsing to a disposable copy. In Edit Clip apply a
recognizable crop and rotate by 180°. Compare the same frame during playback,
while paused, after seeking and in the finished file.

**Windows cursor timing.** Record a second short take. Click before recording starts,
then click on a visible target during recording. Pause, move and click elsewhere,
resume and click on a new target. Stop and move the pointer while encoding finishes.
Compare the cursor sidecar, preview and decoded export on the active recording clock.
Clicks before the take, during pauses and after stop must stay out. The first frame
must respect the initial visibility of the cursor. Verify that the two recorded clicks
still line up with their targets after a Transcript cut. Use a hidden-cursor source
for the initial-visibility check and record a skip if none is available.

## Check the rules of 24 December

None of these needs a paid generation. For a generated voice or camera, use the local media of
the [offline rehearsal](#generate-and-restore) (TS-21). Never confirm a summary showing **Paid fal.ai**.

- [ ] **TS-35 Older generated voice.** On a copy, open a project whose generated voice was made
  and saved by RC6 or earlier. Play it with the text in view. The line follows
  the words as they are heard, and a click after a word puts it where that word ends. No provider is called.
  Edit, undo, save and reopen: the words keep their times.
- [ ] **TS-36 Insert inside a generated voice.** Click right after a word in the middle of a
  generated clip and record a sentence. The generated voice stops after that word, the take plays,
  then the voice goes on with the next word. No word is lost or heard twice, and the clip grows by
  the take. Undo, then type a sentence at the same place, then another at the end of the clip. Only
  the typed words have a dotted curve. Every other word keeps its voice, and the line still follows
  it. Undo gives the clip its length back.
- [ ] **TS-37 System sound stays.** Record with the microphone while the computer plays a steady
  sound. Erase one word and record over another. The system sound keeps its level before, during
  and after both, in the preview and the export. On an older take with a single mixed track, both
  sounds are replaced together.
- [ ] **TS-38 Untouched camera.** In an unedited take with a camera and a pause longer than 5 s,
  the camera stays through the pause, in the preview and the export. Move, then cut a clip with a
  generated voice. No generation starts.
- [ ] **TS-39 Transcription is offered once.** A recording that was never transcribed offers it.
  Transcribe, erase every word, save and reopen. The offer does not come back.
- [ ] **TS-40 Keyboard in the text.** The arrows, `Home`, `End` and select all move the caret or
  the selection the same way on the three systems, across words, blanks, a cut and an insertion.

## Headless companion checks

Run these checks alongside the desktop cases. They launch both [native MCP entry points](../architecture/mcp-server.md#native-v3-transcript-and-media)
over stdio and inspect saved projects and decoded media. They provide no Computer Use coverage.
Use a scratch project directory. Keep a clean copy of all source recordings.

### What a headless pass covers

The CLI's `mcp` command and `openscreen-mcp`
expose the same tools. Keep the saved project closed in the editor while editing it.

| Task | What the agent can verify through MCP | What still needs a desktop or live check |
|---|---|---|
| Prepare footage | Create a project with `createProject`, save a checkpoint with `createCheckpoint` and append one recording per `importRecording` call. Each import creates a fresh asset, optionally with its own camera file. To copy an edited occurrence use `editNarration` with `op: "duplicate"`. Keep both source paths available. | Choose a screen, window or physical device, grant permission and verify the live view, recording control and camera framing. |
| Recognize speech | `transcribeClip` uses installed Whisper on the original audio of a fresh clip. `transcribeFile` returns timed text for a separate file. A WAV with its measured duration can be kept as a `take`. | Check live microphone levels, streaming text, device failure messages and the final keep-voice dialog. A file import does not exercise a live input. |
| Edit narration | `getNarration` and `editNarration` address Unicode offsets and clip occurrences, with preview, insert, overtype, extend, erase, cut, duplicate, fill and per-layer restore. Inspect the returned revision and reopen the saved project. | Check hit testing, caret placement, selection, context menus, marker visibility, undo shortcuts, drag reordering and synchronization during playback. |
| Prepare voice and camera | Set voice and camera independently. Use `reviewNarration` with existing footage or temporary consented samples. `generateNarration` can reuse the local cache without a provider call. | Check guided capture, live progress, cancellation and editing outside Transcript during generation. A fresh paid result needs separate approval even when requested through MCP. |
| Deliver | Read and set caption options, export SRT or WebVTT and use `exportVideo` with the native compositor to render MP4 or GIF. Supply fresh absolute output paths. | Check subtitle layout and camera visibility in the editor and compare them with decoded output. Watch a real generated result to assess intelligibility, lip-sync and transitions. |

The automated checks use local synthetic cache entries. They verify the planned work,
refusal of unapproved spending and composition of known media. They cannot establish
provider uptime, billable completion or the visual quality of a live generated face.
Report those checks separately. A device-free run cannot close the Computer Use checklist.

### Run the headless checks

From `crates/`, with the platform FFmpeg SDK and executable available, run the following command.
Release and packaged-binary tests fail if FFmpeg is unavailable. A developer build without the
compositor may skip media tests. Log such skips explicitly and exclude them from release results.

```sh
cargo test --locked -p openscreen-cli --features compositor-bridge --test narration_stdio -- --nocapture --test-threads=1
```

To test the shipped programs, set `OPENSCREEN_MCP_BIN_DIR` to the absolute folder
containing both extracted executables. The harness stops if either is missing. Without
this override it uses the two binaries built by Cargo.

On Windows, MCP-10 needs Windows PowerShell to create an NTFS junction in the disposable
test profile. This is a dependency of the test harness only. The updated harness uses
`%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe` directly so an isolated
`PATH` works. An earlier harness needs that directory on `PATH`. Keep Windows mount
protections enabled. Inspect the link metadata and its target without traversing it,
then require the server to refuse the insert and verify the external folder stays empty.
If short file names are available, repeat MCP-10 with the existing 8.3 alias of the
scratch folder in `TMP` and `TEMP` for that test process only. The junction can report a
long path for the same folder. Compare the resolved target and expected folder without
resolving the junction itself. Leave system settings unchanged.

The local Whisper check is opt-in. Install the native `whisper-stt-server` and a compatible
`ggml-*.bin` model first. Set `OPENSCREEN_MCP_WHISPER_MODEL` to its absolute path and
`OPENSCREEN_MCP_STT_MEDIA` to a short MP4 with clear English speech including “screen” and
“video”. For a reproducible text use “Welcome to the screen recording editor. Today we will
create a short video. You can change the captions and save the video.” Use synthetic test
media. Set `OPENSCREEN_MCP_ARTIFACTS` to a fresh evidence directory to retain the exported
MP4, export metadata and Whisper SRT.

```sh
cargo test --locked -p openscreen-cli --features compositor-bridge --test narration_stdio -- local_whisper --ignored --nocapture --test-threads=1
```

To add the original Windows TR3-07 reproduction, set `OPENSCREEN_MCP_TR3_07` to the
folder containing disposable copies of `StableCopy.openscreen` and
`recording-1797553430408.mp4`. No personal recordings are distributed with these tests.
When the variable is absent, MCP-12 covers the synthetic recording only. Run the entire
suite including Whisper with `--include-ignored` in place of the test name and `--ignored`
in the command above.

| Case | Expected result |
|---|---|
| MCP-01 | Both binaries initialize with the native version. Unicode offsets, checkpoint and revision checks, cuts, restoration and edits on a duplicate survive reloading. |
| MCP-02 | A WAV take retains its source. Text-only keeps the supplied words. A mismatched duration is rejected. |
| MCP-03 | An insertion produces real frozen footage. Local cached voice and camera render with no API key. Camera-only works independently. A missing authorization or stale plan stops provider work. Restoring one layer leaves the other intact. Decode the MP4 and check audio, frame count, duration and camera placement. Record media `fps` separately from `throughputFps`. |
| MCP-04 | Removing one camera marker restores the complete multi-word passage including its pause and leaves the duplicate unchanged. |
| MCP-05 | Migrate the 2.5.0 single-recording project shape, resolve the actual duration and keep the input intact. Probe the actual MCP 320 × 180 and CLI 180 × 320 exports. Verify that `tools/list` and the renderer accept 180–8192 pixels on either side. Reject out-of-range values before creating a file. |
| MCP-06 | After a two-second pause, preview overtyping eight words into two seconds. Apply `extendIfNeeded` to add only the 1.2 s shortfall. Check the following clip's position, stale revisions and rollback. |
| MCP-07 | Create a project, import two recordings including a separate webcam, reject a silent transcription, edit caption style and export SRT and WebVTT. Check both clip timestamps, disabled burn-in and refusal to overwrite files. |
| MCP-08 | With the local model, transcribe the second occurrence of a recording, verify source isolation and export timed SRT. Decode a WAV, run `transcribeFile`, then attach it via `take` using the exact returned duration and text. |
| MCP-09 | Open a project from a previous profile with a missing freeze frame and two linked occurrences. Confirm inspection creates no file. Export 140 frames, regenerate on edit, duplicate the hold and verify that the original profile is untouched. Malformed or unrelated paths cannot be used as output. Existing linked footage stays in place. |
| MCP-10 | Redirect the cache directory in a disposable profile with a Unix symlink or an NTFS junction. The Windows test invokes Windows PowerShell locally to create the junction. A new insert must fail before rendering. The linked target remains empty and the timeline stays unchanged. |
| MCP-11 | Use a temporary MP4 and WAV on a clip with sound and no webcam. Review camera only. Change one byte of each sample without changing its size or timestamp. Both stale approvals must fail. Restore the files, render from cache and remove only the camera. Review an automatic cloning model and verify it selects the supplied WAV. A cached voice must leave the saved profile and speaker ID unchanged. |
| MCP-12 | Insert at the very end of a variable-rate recording with a trailing audio-only interval. The last real picture is green after a red sequence. Decode all 12 still frames and check that all are green. With the optional VM fixture, also compare all 12 frames against the last decoded source frame and check the full export duration after the existing cut. |
| MCP-13 | Launch both stdio entry points without edits in a fresh profile and remove provider keys from the environment. Check all four direct provider tools for an explicit cost warning in `tools/list`. Each must return `consent_required` before checking avatar setup or credentials. Verify the same refusal for paid V3 generation, a review with external samples, voice scheduling, profile updates and camera switching. Check the original project after both runs. |
| MCP-14 | On a silent clip, write a space and a line break in Overtype. Check the two-character range and empty request list. Fill both media, reopen via the other server and verify the review stays empty. Replace the range with “Hello” and expect one voice request. This case was added after rc.1. |
| MCP-15 | Give a four-second clip a take at 0.5–1.5 s and duplicate it. Remove seconds 2–3 from the first occurrence and set its speed to 2×. Export SRT from the standalone server and WebVTT from the CLI server. Expect cues at 0.25–0.75 s and 2–3 s with an unchanged project. |

For MCP-03, MCP-05 and MCP-09 check the center of the test pattern on every decoded frame
and verify motion after the insertion. File duration, a correct audio track and a visible
camera can all survive a failed screen decode. A black or permanently frozen main clip fails.

For the 110-frame MCP-03 pattern at 25 fps, exclude its ten-frame hold. Measure the
absolute luma difference between consecutive decoded frames across all 100 moving frames.

```sh
ffmpeg -loglevel error -i mcp-insert-export.mp4 -vf "trim=start_frame=10,tblend=all_mode=difference,signalstats,metadata=mode=print:key=lavfi.signalstats.YAVG:file=-" -an -f null -
```

Expect 99 comparisons. Inspect any mean difference below 0.2 on the 0–255 scale
and match the source frame number at the same time. This threshold only applies to
this continuously moving fixture. A later frame can skip ahead and mask the error
in a duration check. See the [decoded comparison](rc3-mcp.md#sdk-client-and-independent-decode-checks).

### SDK client over loopback HTTP

- [ ] Repeat the stdio agent flow with each executable using `--http 0`. Set
  `OPENSCREEN_MCP_TOKEN` to a fresh temporary value and connect an SDK client to
  the printed loopback address at `/mcp` with a bearer header. Do not retain tokens
  in logs. Check tool discovery, a checkpoint, import, independent transcription of a
  duplicate, preview and actual insert, both captions and video export. Reject a paid
  plan with `allowPaid: false` and check the revision is unchanged. For the offline
  batch, apply cached speech, export, restore the checkpoint and review again. Compare
  timings, voice count, cache hits and file contents with the [reference run](rc3-mcp.md#sdk-over-loopback-http).

### Additional checks outside the automated cases

**End cut on a duplicate.** Duplicate a 10 s clip at the end. Use `getNarration` to
locate the first and last text offsets on the duplicate, including pauses. Cut the
entire range with `editNarration`. Read the marker back and export at 24 fps. Restore
using its `clipId` and `sourceSec` and export to a second path. Check for 240 and 480
decoded frames respectively and compare the last timestamp with the transport clock.

**Windows decoder checks.** From `crates/` on a machine with D3D11 hardware and
the FFmpeg SDK, run the following command separately from the MCP suite.

```sh
cargo test --locked -p openscreen-compositor --lib -- \
  current_frame_requires_pixels_and_recovers_after_eof_seek \
  a_seek_past_the_last_frame_can_land_on_it \
  a_clip_switch_past_the_webcam_end_holds_its_last_frame \
  playback_off_the_end_of_the_programme_stays_on_the_last_clip \
  --nocapture --test-threads=1
```

Confirm four `CORE_ASSERTIONS_COMPLETED` markers. A `NOT_EXECUTED` message means
the host could not run that hardware test. A plain seek beyond the file must leave
no frame selected. A deliberate hold can use the last valid image. Check that the
next valid seek decodes a picture and that a short webcam and the last clip keep
their own source positions.

**Missing audio metadata.** Import a video without an audio stream and the English
speech fixture into a scratch project. Close it and remove only the optional `audio`
metadata from both assets in that test copy. Before installing a model, try
`transcribeFile` and `transcribeClip` on the video-only input through both
`openscreen-mcp` and `openscreen-cli mcp`. With a checkpoint and edits enabled, expect
a missing-audio error and unchanged project bytes. Install the local model in the
test profile. Run `transcribeClip` on the second clip. Check that only this occurrence
has timed words and that both source files retain their original digests.

**Excluded passages.** On footage without audio or camera, type three words. Request
voice and camera with `setMedia`, then exclude both on the same character range.
Repeat `fill` for voice, camera and both together, reopening the project after each.
Compare `text`, `pieces` and `revision`. The `requests` list describes spans, including
excluded ones. For this range `voice`, `camera`, `missingVoice` and `missingCamera`
must all be false. Confirm that `reviewNarration` returns `empty: true`. A saved edit
can refresh `project.updatedAt`. Check the actual content for unexpected changes.

Duplicate the excluded clip. On its middle word, request voice only in the first
copy and both media in the second. Turn off the second camera, then the first
voice, then the second voice. Run `fill` for both tracks after each of these five
edits using the latest revision. Only the selected word and layer should change
on each edit. Filling again should preserve all six words and their choices.

**16× compatibility.** Use a copy of a 2.5.0 single-recording project with an 18 s
320 × 180 source at 24 fps. Give the first second a blue background, the next eight
red, the next eight green and the last second yellow. Use tones of 330, 440, 550 and
660 Hz in that order. In the 2.5.0 editor data, set a speed region from 1,000 to
17,000 ms at 16×. The Windows test source MP4 had SHA-256
`730b4769fa7997d7bef78527c6b3bbaf56f10630ed022a211caa84789f17d28b`.

1. Run `openscreen-cli migrate` into a new project file. Check both the legacy speed
   value and the materialized timeline range. Use separate copies to test only the
   canonical `timeline.speedRanges` and only the old `legacyEditor.speedRegions`.
2. On each variant, compare `openscreen-cli scene` and `buildScene`. Both should report
   16× from 1 to 17 s. Run `openscreen-cli export` and `exportVideo` at 320 × 180,
   24 fps, using a fresh path for each output.
3. Decode each MP4 and check for 72 frames over 3 s. Expect 24 blue, 12 red, 12 green
   and 24 yellow frames. Confirm pitch and audio length, allowing for AAC padding.
   Verify the original document, migrated input and source video remained intact.

If an earlier candidate has already saved an incorrect 8× range, rerun migration on a
copy of the 2.5.0 original. A stored 8× value can also represent an intentional edit.

The tests use synthetic cached media and remove provider keys from the child processes.
They leave live synthesis, lip-sync quality, physical device access, UI interaction and cancellation
during a paid request to the corresponding desktop checks above.

## Record the outcome

Append a row to the [main results log](manual-e2e-checklist.md#results-log) for each build and
platform. Link the case details and any sanitized screenshots, recordings or decoded frames.
List the exact IDs passed, failed or skipped, including untested parts of a case and the reason.
Keep the first failure, reproduction steps and evidence. After a fix, identify the new artifact,
rerun the failed case, its neighbouring operations and the relevant export, then log the retest.
A partial run stays **Partial**. No row in this document implies a release decision.
