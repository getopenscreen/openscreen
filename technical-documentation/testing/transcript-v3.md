# Transcript V3 — Computer Use release checks

This is part of the [desktop release checklist](manual-e2e-checklist.md#transcript-and-captions).
Read the [latest offline results](rc3-mcp.md#release-retest-79b926b6) alongside the
[Windows](rc3-windows.md), [Mac](rc3-macos.md) and [Linux](rc3-linux.md) desktop logs.
Run each case against the **packaged native RC** on the Windows VM, the Mac and the Vivo Linux desktop.
Use real pointer and keyboard input, screenshots, playback and exported files. Record the version,
commit, artifact hash, OS, display scale, available devices and evidence for each machine.
A build, a scripted model test or a screenshot of an unopened panel leaves the relevant case untested.

Use **2.5.0** on a separate copy to compare existing capture, clip manipulation, playback, caption
layout and export. Use the [new editing rules](../architecture/transcript-v3.md) for narration.
Windows is the reference implementation for the continuous editor. On macOS and Linux first check
which controls the package actually exposes. If it only offers the earlier word view, exercise its
available operations, record the missing editor in TR3-01 and list the blocked IDs and reason.
Never infer one platform's result from another. Use the displayed platform shortcuts for equivalent
actions. Key names below follow the Windows UI.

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
   independent cases from this copy. Create **H**, a typed insertion, in TR3-07 and keep a copy
   for later cases. Also keep a separate 2.5.0 project with captions, a cut and imported audio.
4. **[Mic]** and **[Camera]** require working devices for the success path. Imported fixtures can
   cover editing when hardware is absent. Record missing live capture separately. **[Rendered]**
   accepts a disposable local project with completed voice and lip-sync assets or previously
   approved cached test renders. Keep the matching media and cache together. A local WAV can
   exercise microphone playback or supply a voice reference. It cannot prove remote synthesis.
5. Typing, cuts, local dictation, rendering captions and inspecting a generation plan need no
   provider credits. For a cache-only pass check the review for cached work and the absence
   of **Paid fal.ai** before confirming. Run **[Live]** steps only with media cleared for
   upload, a configured provider and approved spend. Otherwise stop at review, record exactly
   which steps ran and mark the paid remainder skipped. Keep API keys, personal footage and
   unrelated desktop content out of evidence.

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

## Open, navigate and select

- [ ] **TR3-01** Open **Edit → Transcript** with A–E on the timeline. Check one editable
  document in clip order beside the preview and above the ordinary timeline. Select A, D and
  later H in turn. Each keeps the same editor. Clicking back into the text must not swap views.
- [ ] **TR3-02** Compare the clip numbers, time labels and dotted pauses with the saved anchors.
  Seek from a word, the middle of C and the last visible pause. Play across a clip boundary
  and back. The picture, playhead and transcript follow the same passage. Introduce a cut and
  a speed change upstream. Check the displayed playback time again, allowing for rounding.
  For a timed cross-check use 12, 6, 10, 12 and 5 second clips. Double the
  speed of A, cut B from 3 to 5 s and place the caret 3 s into silent C.
  Use Ctrl+Delete twice. Check for one margin marker for the two adjacent cuts
  on C, two individual source ranges, and a 35 s transport. Restore C from
  its marker. Playback should return to 37 s and B should keep its own cut.
  Repeat with captions and compare the five cue boundaries against the
  [measured MP4 and sidecars](rc3-mcp.md#speed-cuts-and-subtitle-timing).
- [ ] **TR3-03** Move inside a word with arrows, drag a range over a line wrap, extend with
  `Shift`, copy and paste accented text, then undo and redo. Use `Ctrl+Home` and `Ctrl+End`
  and toggle playback with `Ctrl+Space`. The caret, selected characters and focus stay visible.
  Spaces typed in the editor belong to the text. In a saved project with linked A
  and D, start at a leading pause and press the playback shortcut twice. Repeat
  while selecting one letter. Save after each pass. Compare the word counts,
  asset IDs, transcript text, queued media and timeline with the saved baseline.
  No empty speech or extra request should appear. Then type two words separated
  by a plain space and verify both words and their separator survive reopening.
- [ ] **TR3-04** Compare the floating controls at a word, a selection and a dotted pause.
  Opening them leaves the lines in place. Check the two deletion tooltips and shortcuts, the
  Insert/Overtype switch and the absence of a start/end stepper on a pause. Dismiss the menu.
  A line should never become selected solely because it contains the caret.
- [ ] **TR3-05** Switch between English and French. Resize the inspector and timeline, use a
  narrow window and a scaled display, and scroll to the final words. Check compact tenths,
  legible clip numbers, reachable markers, microphone and **Generate**. Reflow leaves times,
  words and clip ownership intact. Opening Transcript keeps the chosen timeline height.

## Edit across the footage

- [ ] **TR3-06** Enable captions. Select a mistranscribed word in A and correct its spelling.
  Leave **Voice** off. Listen and compare captions, duration, camera and the same word in D.
  Only A's text and captions change. Enable then disable **Voice** for that word. Review
  reflects the choice without submitting a job or requiring a second pronunciation field.
  In **Overtype**, select only the middle letter “w” of “two” in “One two three.”
  Replace it with “o”. Expect exactly “One too three.” with no extra space and with
  the caret between the two “o” characters. Compare the word’s start and end times,
  caption text and neighbouring words. Reopen and verify D still contains “two”.
- [ ] **TR3-07** Place the caret between two characters inside A, choose **Insert** and type
  a short phrase. Check H on the timeline, a held frame at the insertion point, the original
  footage resuming there and later clips moving by H's duration. Continue typing. The same
  insertion grows. Repeat at project start, at a word boundary and at project end.
  End on a silent clip. Click its last dotted interval to verify Overtype, then press
  Ctrl+End. Verify Insert at the full project duration and type one word. The original
  silence must survive in full before H. Repeat with the microphone when available.
- [ ] **TR3-08** Click five seconds into C. Check **Overtype** and add two words. Verify their
  start against the clock and the remaining dots on each side. The picture advances and the
  duration stays fixed. Switch to **Insert** midway through this text before typing. Existing
  text and duration stay put until the next edit. Repeat an insertion in ample silence.
- [ ] **TR3-09** Put the caret in existing speech, override to **Overtype** and replace a few
  characters. Check the rest of the passage and its source timing. Toggle with `Insert`,
  move between a word and a pause, then select text. Check the suggested mode at each new
  position and that the previous edit retains its timing.
- [ ] **TR3-10** Type a long spoken draft into a short available gap in Overtype. While the
  draft is active check the shortage indication and the blocked generation action. Choose
  **Extend**. Only the overflow adds a frame hold. Verify the following words and footage
  survive. Undo the extension and inspect the original gap.
- [ ] **TR3-11** Select the end of one clip and the start of the next. Replace the range in
  Overtype. Confirm both occurrences keep their source boundaries, the replacement appears
  once across the span, and D stays independent. Undo and redo, then compare the captions
  across the join. Check that typing without a selection stops at a cut or clip boundary.

## Erase, cut and recover

- [ ] **TR3-12** Inside a word press `Backspace`, then separately `Delete`. Each removes a
  character. Use **Erase voice** at a word and on a selection. Listen for silence over the
  removed speech while the picture continues. No cut appears. Repeat on H, including removing
  all its words. Hold `Backspace` while the last letters disappear. Key repeat must stop
  before cutting the newly exposed pause. The held clip and its duration remain. Mixed words
  and dots also keep time.
- [ ] **TR3-13** Erase recorded speech, type different words over it, resize to force a new
  wrap, and hover the speaker marker in the time margin. Restore. Check the original words
  **and** original sound, the neighbouring edits and D. Repeat after saving and reopening.
  A never-voiced typed insertion must not offer an invented original recording.
- [ ] **TR3-14** Press `Ctrl+Backspace` successively at words, then cut a selected range with
  the scissors. Verify shortened playback, collapsed text and corresponding timeline trims.
  Check the margin marker's tooltip, restore it, then undo and redo. Compare the reopened
  space with the original duration. Repeat with `Ctrl+Delete` and across a clip boundary.
- [ ] **TR3-15** Select dots alone and use plain `Backspace`. Repeat at the end of a silent
  interval. Only that silence collapses. Confirm its marker remains reachable even with
  several rows gone. Restore it. Test a fully cut passage and a nearby voice erasure.
  Restoring either leaves the other intact. Cut the last two seconds, then the entire final
  occurrence. At playback end compare both numbers on the transport clock with the decoded
  export duration. Restore from the time margin and compare again. The clip’s raw duration
  stays available for restoration. For example, on a 45.4 s copy cut the final
  1.4 s and move to the end. Both elapsed and total should show 44.0 s. Restore
  the cut and confirm the clock returns to 45.4 s at the new end.
- [ ] **TR3-16** Cut inside H, resize that cut from both timeline edges and observe the text
  and time margin after each drag. The handles keep the transcript open. Restore from the
  margin, then remove H from the timeline. Check that only this last action removes the
  entire clip. Undo and confirm the held frame returns.
- [ ] **TR3-17** Drag a trim across adjacent clips, then reorder one, duplicate it and trim
  only the duplicate. Use the moving preview to verify the drop target. Each affected
  source interval follows its occurrence. Check the visible groups and restoration after
  separation and rejoining. Cut the two middle characters of “This” on H, save, reopen and
  restore. Check the word list, segment text and inserted script all read “This”. Repeat
  by inserting H between the letters of a word in A then deleting H via the timeline.
  Transcribe one of two untranscribed occurrences from the Transcript panel. Save while
  the other is selected and check only the target received word references.
  Repeat with a voice change in D and a duplicate of H. Editing
  or restoring one copy leaves the other's words, cuts and audio unchanged.
  On a clean copy, start with A and D pointing at the same six transcribed words.
  Drag A’s media card back onto the montage strip. The new occurrence must include
  the complete source and all six words. Save, reopen and inspect `wordRefs` in
  the saved project. A, D and the new clip must each have six references, with
  the correct IDs and source order. Repeat with a tail cut on A. The cut stays
  with A. Check that editing the added clip leaves both earlier copies intact.

## Record inside the transcript

- [ ] **TR3-18** **[Mic]** Set Overtype in C, click the microphone or press `Ctrl+M`, speak
  and stop. Check immediate capture in the chosen mode, a responsive level meter, advancing
  muted playback and a stop at the available boundary. After local recognition, the words
  appear in the document before the voice decision. Audition in the visible review dialog.
  Choose **Keep recording**. Play the take in place and verify there is no new draggable
  voice-over pill. Undo the whole take.
  - Repeat with a kept multiword recording over silence and duplicate the clip.
    Export a reference. Erase every word on the first occurrence, leaving
    the duration intact, and check that only its audio and cues disappear.
    Restore all markers for that occurrence in forward order. Repeat the test
    in reverse order and with only the middle word erased. Reopen, export
    and compare the actual decoded samples and cues with the reference.
    Use [the fractional word boundaries](rc3-mcp.md#restoring-a-duplicated-take)
    for the file-based reproduction. Check that the take rejoins where
    continuous and preserves any separate mix change on a neighbouring part.
- [ ] **TR3-19** **[Mic]** Choose Insert in the middle of A. Start recording with the same
  control and confirm a frozen frame. Stop and choose **Text only**. Check inserted text and
  the new hold, no attached microphone take, and the original audio resuming afterwards.
  Repeat with **Keep recording**. Compare duration and lip-sync eligibility.
- [ ] **TR3-20** **[Mic]** Cancel once during capture and once during local recognition
  using a long enough recording. Confirm a responsive editor, released microphone and no
  partial draft, leftover hold or late attachment. Make a fresh take immediately. On a
  longer recording check chunk order and that the final words appear only once.
- [ ] **TR3-21** Try an unavailable microphone and a too-short take. Verify visible errors
  and successful retry with a working device. Test silence or an unavailable recognizer.
  Verify the offered audio-only recovery or cancellation when there are no recognized words.
  With the model already present, test dictation offline. Record whether text arrives during
  capture or after stop. The current Windows recognizer starts after stop.

## Plan media without spending credits

On a disposable copy with no pending work, insert just a space at the end.
The hold remains editable and has a duration. The generation count must stay
at zero, even after filling missing media. Type “Hello” in that same draft.
One pending passage should appear. Compare this with MCP-14.

- [ ] **TR3-22** Compare a corrected word, a new insertion and text over silence. Inspect
  **Voice** and **Camera** at the caret and on a selection. Check that unsounded new words
  request voice, a spelling correction can keep its sound and a filmed passage can opt out
  of camera. Confirm consistent violet speech text, a separate camera indication and no
  conflicting insertion colour. Toggle captions independently.
- [ ] **TR3-23** On mixed A–E and H click **Voice**, then **Camera** in the footer.
  Windows labels this group **Fill in** where space permits. Mac and Linux use a plus
  sign on each button. Check the counts where shown and affected words after each
  action. Existing media and empty pauses stay intact. Exclude one passage while
  another still needs that layer. Repeat fill. Only the eligible passage should change.
  Repeat on a text-only project, then exclude every eligible word on both tracks.
  Check the following behaviours in English and French.
  - On Windows, inspect the new circular arrow and tooltip for including previously
    skipped passages. Click it intentionally. Only that layer should be queued again.
    Undo and check the other layer separately.
  - On Mac and Linux the plus controls still fill missing media. Repeat each action.
    Check the message explains that excluded words remain excluded. No new work
    should be queued. On Mac repeat the same click. The localized message should
    appear again without moving the text or blocking input. Check it clears after
    about four seconds. The project and edit history should be unchanged.
  - Compare a blank project with a project where all media are already present.
- [ ] **TR3-24** **[Camera] [Mic]** Start from an isolated profile without a provider key,
  voice reference or filmed clip. Open **Generate** and follow the missing requirement to
  **AI Settings → Voice & Lip-Sync**. Test device selection, denied access, retry, the
  localized reading prompt and a ten-second video reference. Check retake and reuse in a
  second test project. Return to the plan without submitting. Verify the setup has no
  global enable-on-insert switch and the Camera panel has no filmed/avatar source switch.
- [ ] **TR3-25** Request **Camera** alone for unchanged audible B. With an eligible reference,
  review includes a camera job and a path to confirmation. Check the indicated source for A,
  H, a saved video reference and a borrowed filmed clip. Test insufficient footage and no
  reference. Check the remedy. Select only camera for silent words with no sound and verify
  the skipped reason. Add voice and check the revised plan. Exit with **Back**.

## Generate, cancel and restore

Run the following offline rehearsal even when a live account is unavailable.
Keep the live boxes unchecked until those tests have actually run.

- [ ] **Offline rehearsal for TR3-26–28.** Use a fresh profile without provider
  credentials and the [synthetic 240-passage fixture](rc3-windows.md#offline-background-job-on-the-frozen-windows-zip).
  Seed raw speech only. Confirm that review shows 240 cache hits and no paid work.
  While the app fits speech to the edit, navigate to Media and back, seek, cancel,
  check for zero applied tracks and compare cache timestamps on retry. Reorder one
  clip before the retry completes. Check playback and export, then undo and redo only
  the media application. In fresh profiles delete one clip during fitting and expect
  228 applied passages on 19 clips. Switch projects during another run and check both
  saved projects for late writes. Keep the two original files for comparison.

- [ ] **TR3-26** **[Live]** Review a two-passage voice and camera job. Compare request counts,
  durations and paid work with the selection. Confirm once. Observe stage, passage counter,
  spinner and elapsed time through speech, lip-sync and assembly. While waiting, seek, play,
  change panel, drag a slider and make an unrelated edit. Transcript edits stay locked.
  Return to Transcript and check that success preserves the unrelated change and plays
  exactly one voice and one camera overlay per requested passage. Correct a caption without
  requesting a voice again. The existing take must stay in place without a new paid request.
- [ ] **TR3-27** **[Live]** Cancel in progress. Verify visible cancellation, no partial
  application and restored editing. Test a provider error with the test account or an
  interrupted connection. Check a useful error and retry. A late response must leave a
  cancelled project untouched. Check paid work again before retrying.
  When the provider returns a cancellation URL, check that Cancel also sends
  one cancellation request for that job. Compare the provider's final status
  with the local project. An accepted stop request can still leave a running
  model working. Never infer the bill from the editor status.
  Before using an account run the local queue tests from `crates/` with
  `cargo test --locked -p openscreen-app --lib fal_`. These use a loopback
  server for the queued and in-progress states and for a late cancellation.
- [ ] **TR3-28** **[Live]** In separate runs reorder an unchanged target, then delete or
  alter a target before completion. Check that a valid result follows its occurrence, that
  stale work cannot overwrite the changed clip or its duplicate, and that switching projects
  never applies a result to the newly opened project. Verify one undo of applied media
  preserves other edits made during the job.
- [ ] **TR3-29** **[Rendered]** Restore and request exactly the same passages again. Inspect
  reuse before confirming. Change only caption style, then one phrase, then only its duration,
  then the lip-sync model or reference. Compare the plan after each change. Unchanged
  neighbours stay cached, duration changes can reuse raw speech, and a camera change keeps
  matching speech. Confirm the all-cached case without a provider key. Record any new paid
  requests separately as **[Live]**.
- [ ] **TR3-30** **[Rendered]** Use the separate voice and camera markers on a generated
  passage with original voice and webcam, on B with no webcam, and on H with no original
  audio. Remove one layer at a time. Compare original voice, a kept take or silence, original
  webcam or no overlay, retained typed text and unaffected neighbours. Repeat with camera-only
  output over unchanged text. Play a passage longer than its reference and check the selected
  loop behaviour, transition and audio continuity.

## Reopen and export

- [ ] **TR3-31** Save a project containing a corrected word, a kept take, D, a trimmed H,
  a collapsed pause and, when available, rendered media. Quit fully and reopen. Check words,
  duration, markers, preview, timeline and independent layer restoration. Compare with
  opening the disposable 2.5.0 project. Verify existing cuts, captions, imported music or
  effects and original recordings, then save to a new file.
- [ ] **TR3-32** Export an MP4 with captions. Compare actual file duration, sound, held
  frames, camera visibility and caption timing at both sides of each edited boundary against
  playback. Compare A and D. Restore one cut, remove only one camera replacement, switch
  captions off and export again. Check the expected duration delta, underlying picture,
  unchanged neighbouring media and absence of captions in the decoded file.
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
decoded frames respectively and compare the last timestamp with the transport in TR3-15.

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
