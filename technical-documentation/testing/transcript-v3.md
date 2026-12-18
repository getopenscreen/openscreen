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
  separation and rejoining. Repeat with a voice change in D and a duplicate of H. Editing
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

## Record the outcome

Append a row to the [main results log](manual-e2e-checklist.md#results-log) for each build and
platform. Link the case details and any sanitized screenshots, recordings or decoded frames.
List the exact IDs passed, failed or skipped, including untested parts of a case and the reason.
Keep the first failure, reproduction steps and evidence. After a fix, identify the new artifact,
rerun the failed case, its neighbouring operations and the relevant export, then log the retest.
A partial run stays **Partial**. No row in this document implies a release decision.
