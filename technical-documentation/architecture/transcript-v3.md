# Transcript V3 — editing narration on the timeline

Open **Edit → Transcript** with clips on the timeline. The panel combines text correction,
narration, recording and media requests beside the existing preview. The main timeline remains
the place to move, resize, duplicate or delete clips. **Captions** changes how the words appear
in the picture. **Generate** reviews pending voice and camera work.

For an agent, follow the [native MCP workflow](mcp-server.md#native-v3-transcript-and-media).
[Run the desktop checks](../testing/transcript-v3.md) for a release. Use **2.5.0** as the
reference for retained capture, editing, caption and export behaviour. This page describes the
native editors, including intentional changes to the earlier [transcript and captions
workflow](transcription-and-captions.md).

## Platform scope

| Native shell | Controls to look for |
| --- | --- |
| [Windows](../../crates/openscreen-win/src/narration.rs) | The continuous sheet is active in Edit with the Transcript inspector open on its text subtab and a nonempty timeline. Selecting an ordinary, inserted or duplicated clip keeps this view. The captions subtab and other inspectors have their own content. |
| [macOS](../../native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/) | The SwiftUI editor uses [NarrationCanvas](../../native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/NarrationCanvas.swift) and the [Rust bridge](../../crates/openscreen-win/src/mac_bridge.rs) for the sheet, cursor commands, restoration and review. Check screen, camera and microphone access on the packaged app. |
| [Linux](../../native/linux/openscreen-linux/src/widgets/transcript.rs) | The GTK text view maps changes and selections onto the same sheet. Check the cursor mode, margin markers, recording and generation controls on both the X11 and Wayland sessions used for release testing. |

A shared project format does not establish feature parity. Record missing native controls by
platform. A project that opens correctly still needs playback, edit and export checks.

## One project and three kinds of coordinates

The [project document](../../crates/openscreen-core/src/document.rs) owns the edits.
The [sheet](../../crates/openscreen-core/src/narration.rs) projects that state into text.
The caret, selection, menu, active typing run and job status belong to the editor. Saving
preserves the edits independently of the current wrap width or open panel.

| Field in `AxcutDocument` | Role in Transcript |
| --- | --- |
| `timeline.clips`, `transcripts` | Ordered clip occurrences and their asset-timed words. A clip's `inserted_speech` identifies a hold. |
| `timeline.trim_ranges` | Intervals collapsed from picture, sound and the sheet. |
| `timeline.mute_ranges`, `timeline.erased_narration` | Suppression of sound and recoverable original words, previous mutes and takes. |
| `audio_tracks` | The take or generated speech attached to a passage, alongside independent imported audio. |
| Asset `camera_track` | Filmed material and the camera replacement for the affected passage. |

1. **Source time** identifies a recorded interval. [Transcript operations](../../crates/openscreen-core/src/transcript_ops.rs)
   project a source word into each timeline occurrence whose source bounds cover it. The raw
   timeline coordinate is `clip.timeline_start_sec + (source_time - clip.source_start_sec)`.
2. **Raw timeline time** identifies the interval before playback cuts and speed changes. Each
   sheet piece maps a character range to an occurrence and time range. Caret positions within
   a word use interpolation. A character boundary estimates a position inside a word.
   The sheet omits cut material. Its margin keeps restore targets at the joins.
3. **Playback time** is the duration of retained spans up to the position, including the
   speed applied to each span. The [view](../../crates/openscreen-win/src/narration_view.rs)
   displays compact labels rounded to tenths. Rounding affects presentation only.
   Clip numbers mark changes of occurrence. Longer pauses appear as dotted intervals in
   steps of up to a second. Tiny pauses within a phrase can stay implicit. Erasure markers
   preserve recoverable history even across a short gap.

[Clip operations](../../crates/openscreen-core/src/narration_clips.rs) isolate a shared
occurrence on mutation, preserving its physical media while separating editable metadata and
identifiers. The same source may therefore appear twice with different words, cuts and generated
layers. Inserts split and resequence occurrences. [Edit operations](../../crates/openscreen-core/src/narration/edits.rs)
write source-timed words back into the appropriate segments. [Timeline pills](../../crates/openscreen-core/src/timeline/pills.rs)
group the visible trim portions across clips. Moving an occurrence moves its own portions.
Reordering can separate or rejoin the visible groups.

A cut or an insertion between letters can split one timed token. Its later fragments retain
the original word ID in `fragmentOf`. Rebuilding a cue or an inserted clip's script keeps
those letters together. Removing the trim or hold rejoins compatible fragments within the
same occurrence. A separate edit or a remaining trim can still require distinct fragments.
Older projects have no such marker. The loader leaves their word boundaries intact.

Transcribing from the Windows Transcript panel attaches the result to the occurrence selected
when recognition started. A worker cannot replace a different clip after a selection change.
The Media library and automatic import still target the recording itself.

## Typing, recording and duration

The footage sets the initial duration. A mode belongs to the **next input at the caret**,
including microphone input. Placing the caret in speech suggests **Insert**. A selection or
a dotted pause suggests **Overtype**. The floating menu overrides the suggestion. Changing
mode alone leaves completed edits untouched. At the end of a trailing pause, Ctrl+End
selects the end of the project and suggests **Insert**. Clicking the pause itself still
suggests **Overtype**. A final space distinguishes those two cursor offsets in the
[headless projection](../../crates/openscreen-core/src/narration/dispatch.rs). Agents
must keep the whitespace and use the returned character offsets on the current revision.

| Intent | Action | Result |
| --- | --- | --- |
| Fix a caption | Select the mistranscribed word, type the correction and keep Voice off. | The words and captions change. The recorded sound and picture keep their timing. |
| Change what is said | Edit the selected passage and request Voice. | The passage is marked for speech. The previous recording remains recoverable. |
| Add an explanation | Insert at a character boundary, including the start or end of the document. | A separate `inserted_speech` clip holds a screen frame at the split. Later footage moves by the inserted duration. |
| Narrate moving footage | Place the caret in a pause and use Overtype. | The draft occupies available time at that point. Existing speech, cuts and the clip boundary constrain available room. |
| Replace a range | Select text, potentially across clips, and type in Overtype. | The edit uses the selected time. A cross-clip replacement distributes the text across the affected occurrences. |
| Extend a draft | For an active overlong spoken draft, choose **Extend**. | A hold accommodates the overflow. The editor indicates the shortage before generation. |

Draft timing uses about 0.4 seconds per whitespace-delimited word, with a one-word minimum,
plus 0.2 seconds for each `. , ? ! …`. A new draft in a gap initially takes at least two
seconds **when available**. Continuing the same insertion can grow its hold. Shortening the
text leaves the hold's duration alone. The estimate determines space while editing.
A microphone take has its own measured duration.

### Keyboard and pointer

| Control in the Windows editor | Effect |
| --- | --- |
| Click, drag, arrows with `Shift`, `Home` / `End` | Position or extend the selection. `Ctrl+Home` / `Ctrl+End` reach the document ends. |
| `Insert`, `Ctrl+I` | Toggle the mode or explicitly choose Insert. |
| `Backspace` / `Delete` within text | Edit individual characters or erase the selection while keeping the picture duration. Erasing spoken material leaves silence. |
| **Erase voice** at the caret | Target the word, or the selected passage when one exists. |
| `Ctrl+Backspace` / `Ctrl+Delete` or scissors | Cut the targeted interval from playback. Successive cuts are possible. |
| `Backspace` on dots alone or at the end of silence | Cut the silent span. A mixed text-and-dots erasure keeps its duration. |
| `Ctrl+Space`, `Ctrl+M`, `Ctrl+Enter` | Toggle playback, start or stop recording, or review pending generation. |
| `Ctrl+Z`, `Ctrl+Y` / `Ctrl+Shift+Z` | Undo or redo a project edit. |

The [input handler](../../crates/openscreen-win/src/win_shell/narration_input.rs) stops key
repeat from cutting a newly exposed pause when the last character disappears. A fresh press
can cut the pause. The floating controls adapt to the selection, word or pause. Rewrapping
a line changes neither its source intervals nor the affected selection. For a whole clip removal
use the main timeline. Erasing the words of a held clip leaves that clip available for new text,
a take, a trim or a later deletion.

## Recovery and media precedence

Use the time margin to inspect a marker's tooltip and recover one layer at a time. A cut
shortens playback and collapses the interval. A voice erasure keeps the interval and replaces
its speech with silence. These operations apply to held clips as well as filmed ones.

| Marker | What changes on activation |
| --- | --- |
| Scissors | Reopen the grouped cut and its timeline time, including a cut in a pause. |
| Restore original text and voice | Recover the words saved before erasure and their underlying sound. Text typed over the erasure does not become the original. |
| Remove generated voice | Preserve the authored text and reveal the earlier take, source sound or silence. An unvoiced typed insertion has no original transcript to restore. |
| Camera | Remove the replacement over that passage. The filmed webcam reappears if present. With no underlying camera the overlay disappears. |

The historical audio and camera are independent. For example, an unchanged spoken sentence can
have a camera replacement only. Removing that overlay keeps the voice intact. Removing a
generated voice preserves unrelated mutes. A kept microphone take belongs to its passage.
Imported music and effects still have their own timeline controls.

The [renderer](../../crates/openscreen-win/src/win_gpu/narration.rs) uses violet for speech
requested or generated, the accent colour for text corrections and a blue underline for a
camera request. A held clip has its own clip number. Use the tooltip and review for the
precise state, especially to distinguish a pending request from an available render.

## Local microphone workflow

[Recording](../../crates/openscreen-win/src/win_shell/narration_mic.rs) uses the current mode
directly. Overtype advances muted playback with the samples recorded, bounded by the available
interval. Insert holds the anchor frame, with a five-minute capture limit. Watch the meter
and stop through the control, `Space` or `Enter`. `Esc` can cancel capture or recognition.

The Windows implementation stops to a WAV first. It feeds local Whisper mono audio in
90-second chunks **after stop**. It then places the words in the sheet before asking
**Keep your recording?**. Audition the take and select **Keep recording** or **Text only**.
If recognition yields no text, the dialog can offer the recording alone or cancellation.
Undo a kept take as a single edit. Local dictation does not submit a voice-generation job.

## Voice and lip-sync

1. **Choose passages.** Voice and Camera apply independently. A selection bounds the action.
   At a caret the camera target may include adjacent words of a matching phrase in the same
   occurrence, without a cut and with gaps under 300 ms. New text in silence and typed
   insertions request speech by default. Camera can accompany requested speech when a camera
   exists on the clip or its insertion parent. Check the actual request in the menu.
2. **Fill gaps.** The footer's **Fill in** actions cover words missing voice or camera.
   Empty silence is excluded. Individual exclusions survive the bulk action. The explicit
   reinclude action can revisit excluded passages.
3. **Review.** **Generate** summarizes the pending plan, including skipped passages, reuse
   and paid work. **Paid fal.ai** identifies a request that needs credits. Captions need
   no generation. A camera-only passage needs audible existing audio. Without that audio,
   add a take or request Voice as well.
4. **Resolve missing inputs.** [Voice & Lip-Sync](../../crates/openscreen-win/src/dialogs_layout/voice_reference.rs)
   brings together the provider key, voice and video references and model settings.
   Select a microphone and camera and read the localized prompt for ten seconds. The saved
   reference is reusable across projects. A voice sample alone cannot provide video. Closing
   settings lets the user review the plan before submitting.
5. **Choose suitable footage.** The planner considers the passage's filmed source or insertion
   parent, a saved video reference or loop, and eligible contiguous filmed material elsewhere
   on the timeline. Review identifies borrowed footage. Lip-sync animates existing frames.
   When the passage exceeds the reference, the configured playback mode affects repetitions.
   A repeated movement can remain visible even with accurate lip-sync.
6. **Confirm generation.** Missing provider work can send selected text, sound and reference
   material to fal.ai and consume credits. Inspect the summary before confirmation. Fully
   cached work can proceed locally. There is no separate Avatar Studio or global camera
   source switch in this flow.

### Reuse and applying completed work

The [planner](../../crates/openscreen-app/src/narration_media.rs) groups compatible adjacent
requests and checks saved media under `tts_cache/narration` in the settings directory.
Different stages have different inputs.

| Reusable output | Inputs that affect reuse |
| --- | --- |
| Raw speech | Speaker identity, model, language and trimmed text. |
| Speech fitted to a passage | Raw speech identity and duration in milliseconds. |
| Lip-sync | Reference identity and offset, geometry, sound identity and offset, duration, model, resolution and sync mode. |
| Camera assembly | Ordered shots, their placement, clip duration and idle source. |

After attaching a completed take, the planner clears the request. A later caption correction
or trim can keep the take until the user asks for voice again. Changing caption style alone
leaves these inputs intact. A duration change can reuse raw speech and still invalidate
fitting and lip-sync. A camera-only change can preserve both speech stages. The review
distinguishes cached work from requests requiring provider access.

The [worker](../../crates/openscreen-app/src/narration_generate.rs) reports
[progress](../../crates/openscreen-win/src/narration/progress.rs) through preparation, voice,
lip-sync and assembly. The panel shows activity, elapsed time and passage progress. Transcript
mutations are locked during a job. Navigation, playback and other editor work remain available.
Use **Cancel** to stop. Leaving the panel keeps the job running.
On the frozen rc.1 build cancellation stops local polling. The subsequent
integration build also sends one stop request to the [fal queue](https://fal.ai/docs/documentation/model-apis/inference/queue)
when it supplies a cancellation URL for the same job and origin.
A model that has already started can still finish. Check the provider before
authorizing a retry. The editor discards any late result for the cancelled job.

`commit_render` checks the current project, occurrence and asset, source bounds and path,
insertion metadata, camera track, words and takes before applying output. An unchanged target
can move. Deleted or changed targets must never receive stale output. Eligible results are
applied to the current document in one undoable edit so unrelated changes survive. The
[audio mixer](../../crates/openscreen-core/src/audio_live.rs), [camera](../../crates/openscreen-core/src/camera.rs)
and [caption layer](../../crates/openscreen-core/src/captions.rs) provide the playback and
export checks for the same project state.

## Test references

[Editing and export cases](../../crates/openscreen-win/src/narration/tests.rs) cover caret and
timing rules, duplicates, cuts and restoration. The planner and worker modules include cache
and application tests. From `crates/` on a configured Windows build host run the targeted suite.

```sh
cargo test --locked -p openscreen-win --features compositor-bridge --lib narration -- --test-threads=1
```

The opt-in export tests need the native compositor, FFmpeg and D3D11. Run them on a capable host.

```sh
cargo test --locked -p openscreen-win --features compositor-bridge --lib narration::tests::export_ -- --ignored --test-threads=1
```

Keep these results separate from the [desktop pass](../testing/transcript-v3.md). Only the
desktop pass exercises actual hit targets, device access, UI responsiveness and the packaged
application on each OS.
