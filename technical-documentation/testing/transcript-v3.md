# Transcript V3 — Computer Use release checks

This is part of the [desktop release checklist](manual-e2e-checklist.md#transcript-and-captions).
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

## Open, navigate and select

- [ ] **TR3-01** Open **Edit → Transcript** with A–E on the timeline. Check one editable
  document in clip order beside the preview and above the ordinary timeline. Select A, D and
  later H in turn. Each keeps the same editor. Clicking back into the text must not swap views.
- [ ] **TR3-02** Compare the clip numbers, time labels and dotted pauses with the saved anchors.
  Seek from a word, the middle of C and the last visible pause. Play across a clip boundary
  and back. The picture, playhead and transcript follow the same passage. Introduce a cut and
  a speed change upstream. Check the displayed playback time again, allowing for rounding.
- [ ] **TR3-03** Move inside a word with arrows, drag a range over a line wrap, extend with
  `Shift`, copy and paste accented text, then undo and redo. Use `Ctrl+Home` and `Ctrl+End`
  and toggle playback with `Ctrl+Space`. The caret, selected characters and focus stay visible.
  Spaces typed in the editor belong to the text.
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
  Restoring either leaves the other intact.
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

## Record inside the transcript

- [ ] **TR3-18** **[Mic]** Set Overtype in C, click the microphone or press `Ctrl+M`, speak
  and stop. Check immediate capture in the chosen mode, a responsive level meter, advancing
  muted playback and a stop at the available boundary. After local recognition, the words
  appear in the document before the voice decision. Audition in the visible review dialog.
  Choose **Keep recording**. Play the take in place and verify there is no new draggable
  voice-over pill. Undo the whole take.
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

- [ ] **TR3-22** Compare a corrected word, a new insertion and text over silence. Inspect
  **Voice** and **Camera** at the caret and on a selection. Check that unsounded new words
  request voice, a spelling correction can keep its sound and a filmed passage can opt out
  of camera. Confirm consistent violet speech text, a separate camera indication and no
  conflicting insertion colour. Toggle captions independently.
- [ ] **TR3-23** On mixed A–E and H click **Fill in → Voice**, then **Camera**. Check the
  counts and affected text after each action. Existing media and empty pauses stay intact.
  Exclude one passage, repeat fill and check the exclusion. Check the explicit action to
  include previously skipped passages when available. Repeat on a text-only project.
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

## Headless companion checks

Run these checks alongside the desktop cases. They launch both [native MCP entry points](../architecture/mcp-server.md#native-v3-transcript-and-media)
over stdio and inspect saved projects and decoded media. They provide no Computer Use coverage.
Use a scratch project directory. Keep a clean copy of all source recordings.

From `crates/`, with the platform FFmpeg SDK and executable available, run the following command.
Release and packaged-binary tests fail if FFmpeg is unavailable. A developer build without the
compositor may skip media tests. Log such skips explicitly and exclude them from release results.

```sh
cargo test --locked -p openscreen-cli --features compositor-bridge --test narration_stdio -- --nocapture --test-threads=1
```

To test the shipped programs, set `OPENSCREEN_MCP_BIN_DIR` to the absolute folder
containing both extracted executables. The harness stops if either is missing. Without
this override it uses the two binaries built by Cargo.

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
| MCP-05 | Migrate the 2.5.0 single-recording project shape, resolve the actual duration, keep the input intact and export it through CLI and MCP. |
| MCP-06 | After a two-second pause, preview overtyping eight words into two seconds. Apply `extendIfNeeded` to add only the 1.2 s shortfall. Check the following clip's position, stale revisions and rollback. |
| MCP-07 | Create a project, import two recordings including a separate webcam, reject a silent transcription, edit caption style and export SRT and WebVTT. Check both clip timestamps, disabled burn-in and refusal to overwrite files. |
| MCP-08 | With the local model, transcribe the second occurrence of a recording, verify source isolation and export timed SRT. Decode a WAV, run `transcribeFile`, then attach it via `take` using the exact returned duration and text. |
| MCP-09 | Open a project from a previous profile with a missing freeze frame and two linked occurrences. Confirm inspection creates no file. Export 140 frames, regenerate on edit, duplicate the hold and verify that the original profile is untouched. Malformed or unrelated paths cannot be used as output. Existing linked footage stays in place. |
| MCP-10 | Redirect the cache directory in a disposable profile with a Unix symlink or an NTFS junction. The Windows test invokes Windows PowerShell locally to create the junction. A new insert must fail before rendering. The linked target remains empty and the timeline stays unchanged. |
| MCP-11 | Use a temporary MP4 and WAV on a clip with sound and no webcam. Review camera only. Change one byte of each sample without changing its size or timestamp. Both stale approvals must fail. Restore the files, render from cache and remove only the camera. Review an automatic cloning model and verify it selects the supplied WAV. A cached voice must leave the saved profile and speaker ID unchanged. |
| MCP-12 | Insert at the very end of a variable-rate recording with a trailing audio-only interval. The last real picture is green after a red sequence. Decode all 12 still frames and check that all are green. With the optional VM fixture, also compare all 12 frames against the last decoded source frame and check the full export duration after the existing cut. |
| MCP-13 | Launch both stdio entry points without edits in a fresh profile and remove provider keys from the environment. Check all four direct provider tools for an explicit cost warning in `tools/list`. Each must return `consent_required` before checking avatar setup or credentials. Verify the same refusal for paid V3 generation, a review with external samples, voice scheduling, profile updates and camera switching. Check the original project after both runs. |

For MCP-03, MCP-05 and MCP-09 check the center of the test pattern on every decoded frame
and verify motion after the insertion. File duration, a correct audio track and a visible
camera can all survive a failed screen decode. A black or permanently frozen main clip fails.

The tests use synthetic cached media and remove provider keys from the child processes.
They leave live synthesis, lip-sync quality, physical device access, UI interaction and cancellation
during a paid request to the corresponding desktop checks above.

### Headless test evidence

These entries describe source builds of 3.0.0-rc.1. The desktop release log tracks the
packaged builds separately. A short set of passing checks does not cover later additions.

| Build and platform | Observed coverage |
|---|---|
| Windows host, `24f65895c975e508085171452d38e51d29086264` | MCP-01 through MCP-06 passed. NVENC H.264 and AAC, 110 frames at 25 fps, 4.4 s. The decoded MP4 contained the expected 660 Hz tone and camera overlay. MP4 SHA-256 `32d4898674be7d110cf52a49513da2014b13f3a99dd03816434151f9236595e3`. This was a host run outside the Windows VM. |
| Linux Vivo, `239896455f4fee889f1dfbf63fa8bb238c6cdd10` | MCP-01 through MCP-05 passed. VAAPI H.264, 25 fps, 4.4 s. MP4 SHA-256 `78b42292d0963bd25462566513bfe3df30a6f51c505b1bca20f4b568dbd2c1e0`. |
| Apple M1, macOS 27.0.1, working build `cliMac4`, 18 December 2026 at 01:17 Paris time | MCP-01 through MCP-06 passed. MP4 SHA-256 `5b301d7bec45f00204703902eb551a5d001e0a3ad13609391dda59f399c8d5ef`. The working copy had no pinned commit. |

On 18 December 2026 the following working builds also ran MCP-07 and the opt-in MCP-08.
The fixture was a synthetic English recording with SHA-256
`c2b62330eb58791d0caf7b49952689cbd0efbc2f44c02d80874737910c763771`.
The hashes identify the tested executables, including changes made after the preceding commits.

| Platform and build | `openscreen-mcp` SHA-256 | Checks |
|---|---|---|
| Windows host, 01:31 Paris time | `d58e2c93a241e8b2227926c77262eb3548c3feef1b50dae93187ecb150c9c0f4` | MCP-01 through MCP-08 passed, including a 9.408 s WAV take. |
| Vivo, Ubuntu 24.04.4, 01:31 Paris time | `0bcff87ece905c8b86882b066920d1502aaf13133c9b0bfb7436d8f60afc266a` | MCP-01 through MCP-08 passed, including a 9.408 s WAV take. |
| Apple M1, macOS 27.0.1, `cliMac5` | `b6b19d36c3b3dd128417e9f9b5475de12e0b2624f69a5a7b42aea0aa4cacccbe` | MCP-01 through MCP-08 completed. The image check below invalidated the MCP-03 result on this build. |

The Mac `cliMac5` export had a 3.96 s black screen after the 0.4 s insertion. The earlier
test had only checked frame count, camera placement and audio. After fixing the MPEG-4
Part 2 decoder selection, `cliMac6` passed MCP-01 through MCP-08 with the additional image
and motion checks. FFmpeg found no black spans. The retested MCP executable SHA-256 was
`25eb524c346c1f862392d077a3169b39c40a3cfbd5ddee38abcfb2dff1a445a8`.
The exported MP4 SHA-256 was `786a615e06e90dfd9db3e2297f2e1efa4d8a9a2fc666454da8e2a96ee1becf82`.

All three runs returned the same 22 words across four cues. The first cue began at 9.870 s
on the second occurrence. The last cue ended at 17.770 s. The boundary between cues two and
three differed by 80 ms, at 14.630 s on Windows and macOS and 14.710 s on Linux. For local
speech recognition compare the words, cue order and timestamps across devices. A checksum
difference alone cannot distinguish a timing change from a missing word.

#### Pinned source build `aaa66cfdc0228f4b0b1fdd1dc6d404eb7a3dd8a7`

This build predates MCP-11 and MCP-12. The checks include full screen-content detection and local
Whisper recognition. On Windows the junction check used a disposable profile and a
separate stdio process. The Rust suite includes the analogous symlink check on Unix.

| Platform | Result | `openscreen-mcp` SHA-256 | MP4 SHA-256 |
|---|---|---|---|
| Windows host | Nine stdio cases passed in 18.66 s. The separate junction check refused the redirected cache and left the foreign directory empty. | `6395da27492584fc38fd452dc5436230123aa45db34dd41bfda7299a903c1070` | `72018ff401b230859190b8e2ea81c9260d04a53d0fb66928a529430a42279dfb` |
| Linux Vivo | All ten stdio cases passed in 42.21 s. | `b458648c25ef0a410f48e16fe63be0bb4017056454525ad48cd71f3c888a294b` | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` |
| Apple M1, macOS 27.0.1 | All ten stdio cases passed. | `8d2d17752e361c72ccf859015332430360aa3a9e8514496b328728df3fe560e8` | `0dbdc5a348bc1bd42e3d3c42cdc0f7ad84719cfe1e4165a6f0c7921471abd14a` |

#### Final-frame regression from TR3-07

The Windows VM's 2.5.0 recording ended at 7.634367 s. The last decoded frame began at
7.617700 s. The saved frame rate was zero, and conversion to 30 fps discarded the one
available input frame before padding it. The resulting container had no video stream.
The fix decodes a short interval leading up to the cursor, extends the last actual frame
and applies output frame rate conversion after padding. The renderer widens the interval
if no picture was available, then checks the rendered stream before publishing.

On the Windows host, the disposable project exported 219 frames at 30 fps, or 7.300 s,
including the original 0.745 s cut and the new 0.4 s hold. Over all 12 hold frames the
largest mean absolute RGB error against the last real picture was 0.699 on a 0–255 scale
at 32 × 24. The test read the original project again to verify it was unchanged.

#### Pinned source build `c790f2d96c4e70b4d9fc63f3c8e58e19f15e8e53`

The Windows host passed MCP-01 through MCP-12 in 28.76 s. This run included a real NTFS
junction, both temporary avatar samples, local Whisper, the synthetic VFR case and the
Windows VM recording. SHA-256 for `openscreen-mcp.exe` was
`8ef49949dd248d41d3254f376903988f8fb92320fabd2d7b8f1b325643d89357`.
The CLI hash was `481b61b779a396cf56ee93e7d488a5aad19991453774c7b2520117328aea35b3`.
The MP4 hash was `72018ff401b230859190b8e2ea81c9260d04a53d0fb66928a529430a42279dfb`.

The same 12 checks were then run against the optimized binaries with
`OPENSCREEN_MCP_BIN_DIR`. The MP4 contained 110 frames over 4.4 s at 25 fps on each
platform. Only the Windows host ran the optional VM recording comparison. Linux and
macOS used the synthetic VFR source for MCP-12.

| Binaries | Result | `openscreen-mcp` SHA-256 | MP4 SHA-256 |
|---|---|---|---|
| Windows host, extracted release package | 12 passed in 14.43 s | `4d025bd3fb0cfcb9f73338445c16b1c2df2b4d53181451ff45c76d77b477310a` | `72018ff401b230859190b8e2ea81c9260d04a53d0fb66928a529430a42279dfb` |
| Linux Vivo, extracted `usr/bin` | 12 passed in 18.42 s | `07528e2ca881502f59df9578c00a9aab476a059143e088914005f845a9e99688` | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` |
| Apple M1, extracted `Contents/MacOS` with an additional local audio mix fix | 12 passed | `8519404e29c93a0a549cc13a0388adf4cc43bfa9d93cad95a79e3738c041f2cd` | `4e8de9d4c21541038d8731d14c3f709dfc9cddc863fb8811967337b150e69d9f` |

The Windows ZIP SHA-256 was
`50baf8500d173e47ec30092287450fb67f6aeb7ede2f86e7bcb5c4b911aa2aeb`.
The same tests passed before packaging in 13.24 s. The CLI and MCP checksums matched
the extracted copies and the packaged run used its own FFmpeg and Whisper executables.

The Mac image included additional edits to `compositor/src/audio.rs` and
`compositor/src/pipeline_macos.rs`. Its DMG SHA-256 was
`6e8d9ca552413fe0a396d31deee12d052f36061d90aae5bd284dc77951a10796`.
A clean build still needs a retest after integration.

The previous Windows package, SHA-256
`25716a78556c1bd284eab1329befe4c9528c7b4e7e0161d9d3ce7afafce7a96c`,
passed MCP-01 through MCP-10 in 9.12 s. It failed the new synthetic MCP-12 check with
`Stream map '' matches no streams` on the final insertion. The test used the extracted
binaries, the shipped FFmpeg and an isolated PATH. MCP-11 had not been implemented.

The later MCP-13 check exposed a missing read-only guard in `ensureAvatarIdleLoop`.
In a clean profile the legacy tool reached the setup check and returned
`avatar_not_configured`. A read-only session must refuse before checking for a portrait
or provider key. The test requires no network access or live provider account.

After adding an early permission check for the four legacy provider tools, the Windows host
passed all 13 cases in 27.24 s on the working build. Both executables returned
`consent_required` for nine calls each. No live synthesis or physical capture was tested.
This is a source retest pending a packaged build containing the fix.

## Record the outcome

Append a row to the [main results log](manual-e2e-checklist.md#results-log) for each build and
platform. Link the case details and any sanitized screenshots, recordings or decoded frames.
List the exact IDs passed, failed or skipped, including untested parts of a case and the reason.
Keep the first failure, reproduction steps and evidence. After a fix, identify the new artifact,
rerun the failed case, its neighbouring operations and the relevant export, then log the retest.
A partial run stays **Partial**. No row in this document implies a release decision.
