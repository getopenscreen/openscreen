# Transcript V3 — editing narration on the timeline

Open **Edit → Transcript** with clips on the timeline. The panel is one continuous text that
follows the whole project. The main timeline remains the place to move, resize, duplicate or
delete clips. **Captions** changes how the words appear in the picture. **Generate…** prepares
the voice and the camera. [The specification](../engineering/transcript-v3.md) holds the
behaviour contract. This page explains how the code carries it.

For an agent, follow the [native MCP workflow](mcp-server.md#native-v3-transcript-and-media).
[Run the desktop checks](../testing/transcript-v3.md) for a release. Use **2.5.0** as the
reference for retained capture, editing, caption and export behaviour. This page describes the
native editors, including intentional changes to the earlier [transcript and captions
workflow](transcription-and-captions.md).

## Platform scope

| Native shell | Controls to look for |
| --- | --- |
| [Windows](../../crates/openscreen-win/src/narration_view/writing.rs) | The text is drawn with the rest of the editor. [transcript_review.rs](../../crates/openscreen-win/src/transcript_review.rs) holds the summary and the advanced control. |
| [macOS](../../native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/) | An AppKit text view, [NarrationCanvas](../../native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/NarrationCanvas.swift), and a [Rust bridge](../../crates/openscreen-win/src/mac_bridge.rs) for the sheet, edits, review and restoration. |
| [Linux](../../native/linux/openscreen-linux/src/widgets/transcript.rs) | A GTK text view on the same sheet. Check the X11 and Wayland sessions used for release testing. |

Every rule lives in the shared core: [edits](../../crates/openscreen-core/src/narration/edits.rs)
for the text and [review](../../crates/openscreen-core/src/narration/review.rs) for the summary,
the advanced control and the originals. The shells draw and pass gestures.

A shared project format does not establish feature parity. Record missing native controls by
platform. A project that opens correctly still needs playback, edit and export checks.

## One project and three kinds of coordinates

The [project document](../../crates/openscreen-core/src/document.rs) owns the edits.
The [sheet](../../crates/openscreen-core/src/narration.rs) projects that state into text.
The caret, selection, prepared choices and job status belong to the editor.

| Field in `AxcutDocument` | Role in Transcript |
| --- | --- |
| `timeline.clips`, `transcripts` | Ordered clip occurrences and their asset-timed words. A clip's `inserted_speech` identifies a hold. |
| `timeline.trim_ranges` | Intervals collapsed from picture, sound and the sheet. |
| `timeline.mute_ranges`, `timeline.erased_narration` | Suppression of sound and recoverable original words, previous mutes and takes. |
| `audio_tracks` | The take or generated speech attached to a passage, alongside independent imported audio. |
| Asset `camera_track` | Filmed material and the camera replacement for the affected passage. |
| `original_narration` | The project before its first transcript edit, as JSON text. **Restore originals…** reads it, so it works after a reopening. |

1. **Source time** identifies a recorded interval. [Transcript operations](../../crates/openscreen-core/src/transcript_ops.rs)
   project a source word into each timeline occurrence whose source bounds cover it. The raw
   timeline coordinate is `clip.timeline_start_sec + (source_time - clip.source_start_sec)`.
2. **Raw timeline time** identifies the interval before playback cuts and speed changes. Each
   sheet piece maps a character range to an occurrence and time range. Caret positions within
   a word use interpolation. A character boundary estimates a position inside a word.
   Cut words stay in the text, struck through, with one trash icon that undoes the cut.
3. **Playback time** is the duration of retained spans up to the position, including the
   speed applied to each span.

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

## Typing and duration

Typing writes over the footage at the caret and never changes the length of a filmed clip.
Erasing text leaves timed silence. Only a cut shortens playback. An inserted clip is elastic:
it holds a screen frame and grows with its text. Typing never starts a generation.

Draft timing uses about 0.4 seconds per word, plus 0.2 seconds for each `. , ? ! …`.
A generated voice has its own measured duration, without the silence the model adds around it.
A voice shorter than its passage keeps its natural speed. A longer one is accelerated to fit.

The timeline draws the real sound curve wherever a clip has sound, including a generated voice.
Dots mark text that still has no voice.

## Voice and lip-sync

**Generate…** opens a summary with two linked switches. Without a voice there is no camera to
follow it. **Advanced control** shows the same text read-only and lets each passage keep,
generate or remove its voice and its camera. A `Plan` holds these choices beside the document.
Nothing changes in the project until the summary is confirmed.

1. **Missing inputs.** [Voice & Lip-Sync](../../crates/openscreen-win/src/dialogs_layout/voice_reference.rs)
   brings together the provider key, voice and video references and model settings. Closing the
   settings returns to the summary.
2. **Footage.** The planner considers the passage's filmed source or insertion parent, a saved
   video reference or loop, and eligible filmed material elsewhere on the timeline.
3. **Cost.** Missing provider work can send selected text, sound and reference material to
   fal.ai and consume credits. The summary says so before the confirmation. Fully cached work
   proceeds locally.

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
Independent passages run at the same time, up to six, and each lip-sync starts as soon as its own
voice is ready. fal.ai queues whatever exceeds the account's concurrency limit. Passages that
share a paid file run one after the other, so it is requested once. Untouched webcam footage is
extracted during the wait. After a failure no further passage starts, and those already sent
finish into the cache.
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
