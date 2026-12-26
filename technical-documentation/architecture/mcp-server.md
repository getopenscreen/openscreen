# MCP server

## Native V3 live MCP, perception, media & skills

The native Rust MCP server (`openscreen-mcp`, wired into `openscreen-app` and `openscreen-cli`)
provides **100% v2.5 tool parity plus all V3 native Transcript, Shader Effects, and Embedded
Skills tools**. The desktop shells (Windows, macOS, Linux), CLI, in-app ACP Chat (`AcpChatController`
bound automatically to ephemeral loopback Live MCP), and external MCP clients all share the exact
same tool registry, schemas, document projection, perception pipeline, media planner, and
compositor renderer.

### Live Mode vs Closed-Project Mode

OpenScreen V3 operates in two modes transparently across both the in-app loopback HTTP server
(`http://127.0.0.1:<port>/mcp`) and the stdio launcher (`openscreen-mcp` / `openscreen-cli mcp`):

| Aspect | Live Mode (project open in desktop editor) | Closed-Project Mode (disk project / headless) |
|---|---|---|
| `projectId` parameter | **Optional** — omit `projectId` (or pass the open project's ID) to target the live open editor document directly. | Required when no live editor is open (`listProjects` lists available IDs). |
| Checkpoints | Optional — every mutating call applies through `LiveEditorHost` as **one undo step** (`Ctrl+Z` / `Cmd+Z`). | **Required** — call `createCheckpoint` first; `restoreCheckpoint` rolls back disk edits. |
| Concurrency guard | Optimistic revision guard (`expectedRevision` checked inside `LiveEditorHost::apply`); concurrent user edits return a conflict telling the client to re-read. | Per-project atomic persistence + stale-revision checks on `editNarration`. |
| Undo & persistence | Live edits appear immediately in the editor canvas/timeline and push onto `CommandHistory` (Windows Win32 `WinLiveEditorHost`, macOS Swift `FfiLiveEditorHost`, Linux GTK4 `LinuxLiveEditorHost`). | Atomic write via `ProjectStore::save_project`. |

### Local App Channel (`mcp-app.json` + Named Pipe / Unix Socket)

When any native desktop shell runs, `McpRuntimeController::start_app_channel()` starts an
authenticated local IPC server (`openscreen_app::app_channel`) and writes
`<config_dir>/mcp-app.json` (`{ pid, endpoint, token }`, mode `0600` on Unix):

- **Windows**: Named Pipe `\\.\pipe\openscreen-mcp-<pid>-<nonce>`
- **macOS & Linux**: Unix domain socket `<config_dir>/mcp-<pid>.sock` (mode `0600`)

Every connection authenticates with the per-launch bearer token from `mcp-app.json`. When an
external client launches `openscreen-mcp` or `openscreen-cli mcp` over stdio, the stdio process
discovers the live desktop via `mcp-app.json` (ignoring stale files whose PID is dead) and
forwards JSON-RPC calls to the running app so live editing, undo history, checkpoints, and live
capture stay unified in one authority. When no desktop app is running, stdio falls back cleanly
to headless disk mode.

### Multimodal Visual & Audio Perception

Six pure-Rust perception tools (`crates/openscreen-mcp/src/tools/perception.rs`, backed by
`AppMcpPerceptionBackend` in `crates/openscreen-app/src/mcp_runtime.rs`) let agents inspect
video, cursor telemetry, and audio mixes without guessing:

- **`getFrames`**: Renders up to 12 frames (`maxWidth` up to 1280 px, or full-resolution `region`
  crop `{ x, y, width, height }` in normalized `[0, 1]` coordinates) from the project timeline or
  a local video file and returns MCP `image` (`image/jpeg`, base64) content blocks alongside
  timestamp captions. Never fabricates placeholder frames.
- **`getContactSheet`**: Renders up to 36 timestamped tiles in a single 1280 px `image/jpeg`
  contact sheet (`compose_contact_sheet`).
- **`getBeforeAfter`**: Compares up to 6 moments between a named/latest checkpoint and the
  current document, returning a 2-column paired `image/jpeg` sheet plus per-moment
  `changedRegion` bounding boxes and changed-pixel fractions (`compose_before_after_sheet`).
- **`getCursorTrack`**: Reads `.cursor.json` telemetry (`read_document_cursor_track`) with
  honest `ok` / `no-sidecar` / `unavailable` status reporting and optional `maxPoints` sampling.
- **`getAudioReport`**: Measures integrated loudness (LUFS, ITU-R BS.1770-4 / EBU R128), true
  peak (dBTP), RMS (dBFS), and silence spans (`>= 0.5 s` below `-60 dBFS`, mapped back to ruler
  seconds) on the project mix, a solo `audioId`, or a standalone media file.
- **`exportAudio`**: Exports the project mix or a single `audioId` track atomically to an unused
  absolute path (`.wav`, `.mp3`, `.m4a`, `.aac`, `.flac`, `.ogg`; gated by edit permission).

### Self-Sufficient Embedded Skills (`listSkills` / `getSkill`)

All 9 workflow Markdown guides from `plugin/skills/openscreen-*/` (including the WGSL
`openscreen-effects/references/cookbook.md`) are compiled directly into `openscreen-mcp` via
`include_str!`:

- **`listSkills`**: Lists all 8 embedded OpenScreen guides (`openscreen-demo`,
  `openscreen-capture`, `openscreen-motion`, `openscreen-effects`, `openscreen-sound`,
  `openscreen-review`, `openscreen-deliver`, `openscreen-avatar`) with titles, summaries, and
  reference files.
- **`getSkill`**: Returns the full Markdown workflow guide or reference (e.g.
  `{ "name": "openscreen-effects", "reference": "references/cookbook.md" }`).

Because the guides are embedded in the MCP binary, sandboxed or ACP agents running with
filesystem access disabled still have the complete editing, capture, review, sound, avatar, and
WGSL effect cookbook at runtime.

### Complete Native Tool Catalog & 3-OS Live Capture

The native server exposes the full **v2.5 + V3** toolset (verified automatically by
`crates/openscreen-mcp/tests/plugin_parity_contract.rs` against `plugin/evals/mocks/openscreen/_tools.json`
and all `plugin/skills/openscreen-*/SKILL.md` files), with optional `projectId` on every
project-scoped tool:

- **Projects, Checkpoints & Media**: `listProjects`, `createProject` (blank or from `videoPath`
  with auto-probe & auto-zooms), `setProjectInfo`, `getCurrentDocument`, `getProjectSummary`,
  `validateDocument`, `buildScene`, `createCheckpoint`, `restoreCheckpoint`, `readCheckpoint`,
  `importRecording`, `importMedia` (video, audio, and `.png`/`.jpg`/`.jpeg`/`.webp` converted to
  a silent `.still.mp4` clip via FFmpeg), `removeMedia`, `setPointerTrack`.
- **Perception & Exports**: `getFrames`, `getContactSheet`, `getBeforeAfter`, `getCursorTrack`,
  `getAudioReport`, `exportAudio`, `exportVideo`, `exportCaptions`.
- **Timeline, Motion, Look & Shaders**: `addZooms`, `addAutoZooms`, `setZoom`, `addZoom`,
  `moveZoom`, `addTrims`, `setTrim`, `addTrim`, `removeTrim`, `setClipRange`, `moveClip`,
  `insertClip`, `duplicateClip`, `removeClip`, `replaceTimeline`, `addSpeed`, `setSpeed`,
  `addAnnotation`, `setAnnotation`, `moveAnnotation`, `addLayoutChange`, `setLayoutPreset`,
  `moveLayoutBoundary`, `setLayoutRegion`, `addAudio`, `setAudio`, `setAspectRatio`,
  `setEditorSettings`, `listStylePresets`, `applyStylePreset`, `removeModifier`, `addEffect`,
  `setEffect`, `setEffectDefinition`, `getEffect`, `checkShaderEffect` (plus
  `openscreen://effects/contract` and `openscreen://schema/v9` MCP resources).
- **Transcript V3, Captions & Avatar**: `getNarration`, `editNarration`, `reviewNarration`,
  `generateNarration` (explicit user approval gate: `reviewId` + `allowPaid: true`),
  `transcribe`, `transcribeClip`, `transcribeFile`, `getTranscriptWords`, `setWordText`,
  `removeWords`, `getCaptions`, `getCaptionSettings`, `setCaptionSettings`, `updateCaptions`,
  `getCaptionTranslationUnits`, `putCaptionTranslation`, `removeCaptionTranslation`,
  `setVocabulary`, `getAudioProviders`, `setAudioSettings`, `insertTranscriptSpeech`,
  `generateTranscriptVoice`, `getAvatarStatus`, `configureAvatar`, `ensureAvatarIdleLoop`,
  `generateAvatarTimeline`, `generateAvatarClip`, `switchClipCameraSource`.
- **Embedded Skills**: `listSkills`, `getSkill`.

### Native V3 transcript and media

Transcript V3 narration (`getNarration`, `editNarration`, `reviewNarration`, `generateNarration`),
local Whisper (`transcribe`, `transcribeClip`, `transcribeFile`), captions (`getCaptions`,
`getCaptionTranslationUnits`, `putCaptionTranslation`, `removeCaptionTranslation`, `setVocabulary`,
`exportCaptions`), and Avatar/Voice tools (`getAvatarStatus`, `configureAvatar`,
`ensureAvatarIdleLoop`, `generateAvatarTimeline`, `generateAvatarClip`, `switchClipCameraSource`)
all share the same approval-gated planner and document mutators across Live Mode and Closed-Project
Mode. Any paid `fal.ai` generation requires an explicit prior `reviewNarration` + user approval
(`reviewId` + `allowPaid: true`).

- **Live Capture (`listSources`, `startRecording`, `stopRecording`, `waitForRecording`)**:
  Routed through `LiveCaptureHost` when a desktop shell is running; in pure headless stdio mode
  with no desktop app connected, these tools return a structured `desktop_app_required` error
  rather than simulating capture:
  - **Windows (`WinLiveEditorHost` in `crates/openscreen-win/src/win_shell.rs`)**: Enumerates
    displays, open windows, WASAPI microphones, and DirectShow/MF cameras via
    `WM_APP_MCP_LIVE`, drives `wgc-capture.exe` + `cursor-sampler.exe`, and synchronizes
    `stopRecording` / `waitForRecording` via a completion `Condvar` until the project and
    auto-zooms are saved.
  - **macOS (`AppServicesStore.swift` via `os_app_mcp_set_live_host`)**: Bridges onto
    `NativeScreenCaptureManager.shared` and `WebcamCaptureManager.shared`. Verifies
    `CGPreflightScreenCaptureAccess()` and macOS 15.2+ system picker requirements, returning
    explicit permission/picker guidance when Screen Recording access or source selection is
    missing.
  - **Linux (`LinuxLiveEditorHost` in `native/linux/openscreen-linux/src/widgets/app.rs`)**:
    Dispatches on the GTK4 main loop to enumerate GDK monitors, PipeWire/PulseAudio microphones,
    and V4L2 cameras, launches `openscreen-pipewire-helper` via the HUD, explicitly flags
    Wayland XDG `ScreenCast` portal confirmation when on Wayland, and refuses cleanly in
    headless sessions without a display server.

### Start the native server

From `crates/`, build the two entry points together with
`cargo build --locked --release -p openscreen-cli --features compositor-bridge`. This requires
the platform FFmpeg SDK. The desktop package supplies the runtime binaries. Either command
starts the same stdio server with its own in-memory checkpoint store.

```sh
openscreen-mcp --projects-dir "/path/to/projects" --allow-edits
openscreen-cli mcp --projects-dir "/path/to/projects" --allow-edits
```

Omit `--allow-edits` for inspection only. For loopback HTTP add `--http <port>` and supply
`OPENSCREEN_MCP_TOKEN` to the process or use `--token`. The desktop HTTP server instead uses
the app's own token and editing preference. The shell's stdio server reads native settings,
avatar references and the local media cache. It uses `FAL_KEY` or `FAL_API_KEY` from its
launching environment for approved provider calls. The running desktop can use its vault.
Keep credentials out of tool arguments and logs.

For an old single-recording project in version 2 JSON, run
`openscreen-cli migrate recording.json --out /path/to/projects/recording.openscreen`.
Use a separate output file. With the original recording available, FFmpeg resolves its
duration and the editor anchors the existing regions to that clip. A stored, previously
migrated project with a single zero-length clip is probed on load as well. A read or
an export keeps the saved project unchanged. A successful edit persists the resolved
metadata. Relink missing footage before attempting to export it.

If a project moves to another profile or machine, the loader first looks for available
recordings and explicitly relinked files. A missing freeze-frame file created by Transcript
is mapped to the current profile's `narration-holds` directory in memory. An edit or video
export can rebuild it from the parent recording. The previous profile is left untouched.
Missing user footage still requires relinking. Keep the parent recording available even
when all you use from it is a still frame.

### Start from an existing recording

For a project that has already been saved, go directly to [editing one occurrence](#edit-one-occurrence).
For a new project, use these tools in the same MCP session with edits enabled.

1. Call `createProject` with `{"title":"Screen demo"}`. Keep the returned `projectId` and
   call `createCheckpoint` with it. The server allocates a fresh ID even for a repeated title.
2. Call `importRecording` with `projectId`, `path` and an optional `cameraPath`. Supply absolute
   paths to the screen video and its separate webcam video. The tool appends one clip and
   reports its `clipId`, `assetId`, `durationSec`, `hasAudio` and `hasCamera`. Keep both files
   available. Repeat to append more recordings. FFmpeg must be able to read each video's
   dimensions and duration.
3. For a recording with speech, call `transcribeClip` with `projectId` and `clipId`. Optionally
   pass a Whisper `language` code and a vocabulary `prompt`. With no language set, Whisper
   detects it. The tool recognizes the screen recording's audio, stores timed words for the
   selected occurrence and returns a word count. A duplicate retains its own transcript.
   Existing text, erased narration and inserted clips are protected against re-transcription.
   Use `getNarration` to read the new text and word offsets.
4. For a recording without speech, place a `write` in a pause or use a separate WAV as a
   `take`. To recognize an audio or video file without changing a project, call
   `transcribeFile` with its absolute `path` and optional `language` and `prompt`. It returns
   `text`, `segments` with word timings, `detectedLanguage` and `durationSec`. For a WAV,
   pass its returned text and duration unchanged to `take` with the original path as
   `voicePath`. That retains the recording. Omitting `voicePath` keeps the supplied text.

Both recognition tools require local FFmpeg, `whisper-stt-server` and an installed Whisper
model. They do not download models or send audio to a provider. The file-based tool requires
`--allow-edits` because it reads a file outside the project. It needs no project or checkpoint.
Microphone capture and camera setup remain desktop operations.

### Edit one occurrence

1. Call `listProjects`, choose the saved project ID, close it in the editor and call
   `createCheckpoint` with that ID in the **same server session**. Reconnects need a new
   checkpoint. Use `restoreCheckpoint` in the same session for rollback.
2. Call `getNarration` with `projectId`. Read `text`, `pieces`, `cuts`, `cameraPassages`, `requests` and
   `revision`. Each piece exposes a clip ID, Unicode scalar indices, timeline seconds and
   source seconds. Space for a pause is represented in the projected text. The indices
   span `[start, end)` and count Unicode scalars, including any silence markers. JavaScript
   clients can index `Array.from(text)`. A cut has a marker, but occupies no text.
   Each `cameraPassages` entry describes one generated camera overlay, even in a pause.
   Use `startSec` and `endSec` to locate it on the raw timeline. To remove it, pass its
   `clipId` and `sourceSec` unchanged to `restore` with `layer: "camera"`.
3. Call `editNarration` with `projectId`, the current `expectedRevision` and a single
   `edit` object. Use the returned offsets and revision for the next operation. If the
   revision is stale, inspect again before editing. The editor's command form is
   `{"type":"editNarration","edit":{...}}`. The MCP tool takes just the inner `edit`
   alongside the project ID. The document remains the source of truth.

| `edit.op` | Other fields | Effect |
|---|---|---|
| `write` | `target`, `text`, `mode`, optional `extendIfNeeded` | `insert` splits footage as needed and renders an immutable freeze-frame MP4 locally. `overtype` uses existing time. Check `shortageSec` before generating. |
| `take` | `atSec`, `durationSec`, `text`, `mode`, optional `voicePath` | Imports a timed transcript at the raw timeline position in seconds. Use `insert` or `overtype`. Supply an absolute local WAV path to keep the take. Its duration must match within 1 ms. Keep that file alongside the project. Omit the path to retain only the supplied text. |
| `erase` | `target` | Removes narration while retaining screen time. |
| `cut` | `target` | Trims the underlying footage and collapses the interval. |
| `setMedia` | `target`, `voice` and/or `camera` booleans | Sets the selected words' generation requests independently. |
| `fill` | `voice` and `camera` booleans | Requests missing media project-wide. Existing takes and explicit opt-outs are preserved. |
| `duplicate` | `clipId` | Duplicates a clip occurrence with independent subsequent edits. |
| `restore` | `clipId`, `sourceSec`, `layer` | Restores one of `voice`, `camera` or `cut` at a source position. A generated overlay can reveal silence or no camera. |

To recover a long erased take, call `getNarration` after each voice restore.
Look for pieces with `erased: true` in the intended clip and source interval.
Pass the next piece’s `sourceStartSec` as `sourceSec`. One marker can cover
part of a phrase. Stop when no erased piece remains in that interval.
Intervals on another occurrence of the same recording are independent.

For a caret, use equal start and end indices. For example, the following arguments insert
speech at the beginning of a project with footage. Replace the ID and revision with live values.

```json
{
  "projectId": "demo",
  "expectedRevision": "current revision",
  "edit": {
    "op": "write",
    "mode": "insert",
    "target": { "start": 0, "end": 0 },
    "text": "Welcome to OpenScreen."
  }
}
```

### Preview and extend an overtype

An editor can keep the current typing session open while you choose **Extend**.
A headless write finishes in one request. To decide before saving, send
`editNarration` with `preview: true`, the current `expectedRevision` and your proposed
`write`. A preview needs no checkpoint. It returns the original `revision`, projected
`text`, `rawDurationSec`, `shortageSec` and `extendedBySec`. It creates no MP4 and saves
no edits. Only `write` supports this preview.

If the speech needs more time, keep the same target, text and revision. Set
`extendIfNeeded: true` **inside** the edit to allow the editor to use **Extend**.
You can preview this version too. After taking a checkpoint, omit `preview` or set it
to false to apply the write and any necessary hold together.

```json
{
  "projectId": "demo",
  "expectedRevision": "current revision",
  "preview": true,
  "edit": {
    "op": "write",
    "mode": "overtype",
    "target": { "start": 10, "end": 10 },
    "text": "Let me show how to export the project.",
    "extendIfNeeded": true
  }
}
```

With the default `false`, the overtype keeps its available time. `shortageSec` is the
estimated shortfall for the current typing run. After an extension, `extendedBySec`
reports the extra screen time. Insertions already create their own holds. A selection
spanning several clips keeps its existing windows. To extend one window, edit it separately.

### Set captions and export subtitle files

`getCaptionSettings` takes `projectId` and returns the effective `settings`, matching
`style` and available `translations`. After a checkpoint, call `setCaptionSettings` with
the properties to change. Named styles are `classic`, `bold`, `minimal` and `light`.
Overrides apply after the style. For example, to enable captions, place them at the top
and limit each cue to six words, use the following arguments.

```json
{
  "projectId": "demo",
  "enabled": true,
  "style": "bold",
  "anchorV": "top",
  "maxWordsPerLine": 6
}
```

The tool schema lists the other position, font size, colour, background and line-length
controls. Use `language` for an existing translation or `null` for the source transcript.
Changes affect caption presentation and never schedule speech or camera generation.

Use `exportCaptions` with `projectId` and an absolute unused `outputPath` ending in
`.srt` or `.vtt`. An optional `language` overrides the current setting for this file.
The output follows playback time, including cuts, speed changes and repeated
occurrences. The frozen rc.1 build omits speed changes from external subtitle
files. For that regression see [the measured example](../testing/rc3-mcp.md#speed-cuts-and-subtitle-timing).
Export also works when burn-in is disabled. A successful response includes `cueCount`
and `bytes`. A project with no timed cues produces an error before creating the file.
Writing a subtitle file requires edit permission. It does not change the saved project.

### Review, render and export

Lip-sync uses filmed project footage or a consented local video. A still portrait alone
is insufficient. There are two ways to provide a video when a clip has no webcam.

- **One request.** Send the same `avatarReference` to `reviewNarration` and
  `generateNarration`. This is the preferred route for an agent handling a temporary
  recording. It leaves the global avatar untouched.
- **Global profile.** Use `configureAvatar` with `videoSamplePath` only when the user
  wants to replace their saved reference across projects. Optional `voiceSamplePath`
  and `voiceTranscript` configure the saved voice sample. `getAvatarStatus` reports this
  saved profile. `openStudio` and live camera or microphone recording require the desktop.

#### Use an existing reference for a single render

Select a passage with sound, then send `editNarration` with `op: "setMedia"`,
`voice: false`, `camera: true` and the selected target. A silent passage needs recorded
or generated speech before lip-sync can use it. Review with the following arguments.

```json
{
  "projectId": "demo",
  "avatarReference": {
    "videoSamplePath": "/path/to/consented-presenter.mp4",
    "voiceSamplePath": "/path/to/consented-speaker.wav",
    "voiceTranscript": "Welcome to OpenScreen."
  }
}
```

The MP4 is required and limited to 128 MiB. The optional WAV is limited to 16 MiB.
Use absolute paths to local files of 1–60 seconds. A guided capture is about ten seconds.
The optional `voiceTranscript` accompanies the WAV and accepts up to 4096 characters.
A model that supports automatic speaker cloning uses the sample when a voice is requested
and the selected speaker is automatic. An existing voice or an explicit preset stays in use.
The current clip's usable filmed webcam still has priority. Inspect
`avatarReference.videoUsed` and `avatarReference.voiceSampleUsed` on the review to see
which supplied samples are selected.

This option requires edit permission. Pass the identical object and the latest `reviewId`
to `generateNarration`, including for cached media. Changing a file's contents, even at
the same path, invalidates the review. The operation reads the approved bytes locally and
uses private temporary files during rendering. It does not install an avatar, save the
temporary speaker ID or retain the reference for another call. Rendered media can remain
in the normal cache. For a paid render, obtain explicit consent before sending audio and
video excerpts to the provider. The provider receives media bytes under generic filenames.
Local paths stay on the host.

#### Apply media and deliver the project

| Tool | How to use it |
|---|---|
| `reviewNarration` | Send `projectId`. Inspect `ready`, `setup`, `empty`, voice and camera requests, cached items, skipped passages without audio, `paid` and `reviewId`. Review is local. |
| `generateNarration` | Send `projectId` and `reviewId`. The default permits local cache reuse only. For a paid plan obtain the user's explicit approval of the reviewed work, then send the matching `reviewId` and `allowPaid: true`. A changed plan requires another review. Voice runs before lip-sync when needed. Camera alone can use existing speech. |
| `exportVideo` | Send `projectId` and an absolute unused `outputPath` ending in `.mp4` or `.gif`. Optional settings include `width`, `height`, `fps`, `quality`, `gifLoop` and `muteRecording`. Export renders the saved project with local media and never initiates synthesis. `fps` is the output frame rate. `throughputFps` is rendered frames divided by wall time. |

A tool error leaves project edits unsaved. Cached media can survive a failed generation.
Legacy `generateTranscriptVoice` schedules speech locally. For V3, use `editNarration`,
`reviewNarration` and `generateNarration` throughout.

**Legacy tools can incur charges immediately.** In an edit-enabled session,
`insertTranscriptSpeech` defaults to voice generation. `generateAvatarClip`,
`generateAvatarTimeline` and `ensureAvatarIdleLoop` can also submit requests directly to
fal.ai. These older tools have no review step. Obtain explicit user approval before invoking
them. A read-only session refuses all four before accessing the media backend. For a single
V3 camera passage use `editNarration` and restore the camera layer independently. The older
`switchClipCameraSource` affects the entire clip and its linked audio and captions.

The native CLI also accepts
`openscreen-cli export /path/to/project.openscreen --out /path/to/new.mp4 --fps 30`.
The compositor feature is required for video export. Run
`cargo test --locked -p openscreen-cli --features compositor-bridge --test narration_stdio`
with FFmpeg available to exercise both real child processes, a temporary project and synthetic
cache entries. The [headless test instructions](../testing/transcript-v3.md#headless-companion-checks)
include the separate local Whisper run. This checks local rendering, cache use and provider refusal.
An actual provider
response and a live microphone still need their own [desktop checks](../testing/transcript-v3.md).

## Electron 2.5 server

OpenScreen offers the in-app agent's tools to MCP clients the user runs themselves (Claude Code, Codex, Cursor, anything that speaks MCP), on any of the user's projects, not only the one open in the editor. The client brings its own model and its own sign-in; OpenScreen never sees, stores or relays those credentials.

The same tools are served over two transports, by two different processes:

| | In-app server (HTTP) | `openscreen mcp` (stdio) |
|---|---|---|
| Process | The running app (the GUI) | A process of its own, started by the client: the app's executable with `mcp` |
| Setup | **AI settings → MCP server**: turn it on, copy the `claude mcp add` / `codex mcp add` command (it carries the token) | `claude mcp add openscreen -- <executable> mcp` ([executables](../../website/docs/cli.md#running-the-cli)) |
| Auth | Bearer token, `127.0.0.1` only, Host/Origin check | None: the client launched the process with the user's rights |
| Edits, recording, export | Off until the user turns on **MCP edits** | Always allowed |
| Project open in the editor | Edited live through the editor, one undo step per call | The same while the app runs: the call is forwarded to it. With no app answering, refused ([the marker](#the-open-in-editor-marker)) |
| Other projects | Read from and saved to their file, a checkpoint first | Same |
| Tools | `listProjects`, the agent's tools, `transcribe`, the project tools (`setProjectInfo`, `importMedia`, `removeMedia`), the checkpoint tools, and the media tools: `listSources`, `startRecording`, `stopRecording`, `waitForRecording`, `setPointerTrack`, `exportVideo`, `exportAudio`, `exportCaptions`, `getAudioReport`, `getFrames`, `getContactSheet`, `getBeforeAfter`, `createProject` | The same |
| A take | Recorded by the app's recording bar, as its Record button records; the editor opens it ([below](#the-media-tools)) | Recorded by a hidden runner of its own process, and made a project there |
| Checkpoints | In the app's memory, shared with forwarded `openscreen mcp` calls, lost when the app quits | In the app's while it runs; otherwise in this process's, lost when it exits, which it does when the client disconnects |

**When the app runs, it is the authority**: `openscreen mcp` forwards its document calls to it ([below](#openscreen-mcp-and-the-running-app)), so one process writes the projects. Only when no app answers do two processes write the same project folder; the [open-in-editor marker](#the-open-in-editor-marker) and the byte compare of `saveProjectIfUnchanged` are then what keep them from overwriting each other's work.

| File | Role |
|---|---|
| [`electron/mcp/openscreen-mcp-server.ts`](../../electron/mcp/openscreen-mcp-server.ts) | The tools both transports serve, the tool runner (routing, refusals, checkpoints), the texts per transport (`mcpInstructions`), and the local HTTP guard. |
| [`electron/mcp/stdio-server.ts`](../../electron/mcp/stdio-server.ts) | `openscreen mcp`: the same server, runner and media tools on stdin/stdout. |
| [`electron/mcp/project-tools.ts`](../../electron/mcp/project-tools.ts) | The project tools the runner runs: rename a project, import a file into its media, remove one. |
| [`electron/mcp/media-tools.ts`](../../electron/mcp/media-tools.ts) | The media tools both servers serve (`createMediaTools`), their capability block per transport (`mediaPreamble`), and `openscreen mcp`'s recorder. |
| [`electron/mcp/app-recorder.ts`](../../electron/mcp/app-recorder.ts) | The in-app server's recorder: a take through the app's recording bar, opened by its editor. |
| [`electron/mcp/editor-document-host.ts`](../../electron/mcp/editor-document-host.ts) | Main-process side of the live document: asks the editor window for a snapshot and hands edits back. |
| [`electron/mcp/app-channel.ts`](../../electron/mcp/app-channel.ts) | The local channel `openscreen mcp` forwards its document calls through to the running app. See [`openscreen mcp` and the running app](#openscreen-mcp-and-the-running-app). |
| [`electron/mcp/mcp-controller.ts`](../../electron/mcp/mcp-controller.ts) | In-app server lifecycle: start when enabled, restart on a port or token change, status for the settings UI. |
| [`electron/mcp/mcp-settings-store.ts`](../../electron/mcp/mcp-settings-store.ts) | `mcp-server.json` (enabled, port, allowEdits) and `mcp-token.enc` (bearer token, `safeStorage`). |
| [`src/lib/ai-edition/store/mcpDocumentHost.ts`](../../src/lib/ai-edition/store/mcpDocumentHost.ts) | Renderer side: answers snapshot / apply requests from the project store, and transcribe requests through the editor's transcription queue. Mounted by `NewEditorShell`. |
| [`electron/ai-edition/caption-tools.ts`](../../electron/ai-edition/caption-tools.ts) | The caption and vocabulary tools, routed there by `executeAgentTool`. |
| [`src/components/ai-edition/McpServerSettings.tsx`](../../src/components/ai-edition/McpServerSettings.tsx) | The settings section: server toggle, the **MCP edits** toggle, port, token, copyable `claude mcp add` / `codex mcp add` commands. |

## One tool surface, two agents

Nothing about the tools is reimplemented. The server registers `TOOL_ARG_SCHEMAS` (names and zod schemas) and `TOOL_DESCRIPTIONS`, and builds its `instructions` around `buildSystemPrompt`, all exported from [`deep-agent/service.ts`](../../electron/ai-edition/deep-agent/service.ts), where `buildTools` builds the in-app agent from the same table. Every call goes through `runDocumentTool`, the function the in-app agent's `documentTool` also calls: the cursor-telemetry read the zoom tools need (for `addAutoZooms`, the timeline wand's plan, `collectAutoZoomSuggestionsForDocument`, over every take on the timeline), then `executeAgentTool`.

So a tool added to the agent appears over MCP with no further work, and the MCP test asserts the listed tools equal `listProjects`, then `OPENSCREEN_TOOL_NAMES`, then the three project tools, then the two checkpoint tools, then the [media tools](#the-media-tools). The caption tools are agent tools like the others (`getCaptions`, `setCaptionSettings`, `getCaptionTranslationUnits`, `putCaptionTranslation`, `removeCaptionTranslation`, `setVocabulary`): the caller translates the captions with its own model and stores them with `putCaptionTranslation`, so neither agent needs the app's provider for it. What the server adds:

- **`listProjects`**, a tool of its own: every project's id, title, `updatedAt`, asset count, and `open` for the one in an editor (this process's, or the app's seen through the marker).
- **`transcribe`**, registered where `McpToolDeps.transcribe` is wired (both transports, by `registerIpcHandlers`), see [Transcription](#transcription).
- **An optional `projectId` on every agent tool and both checkpoint tools**, added to its schema with `.extend()` at registration and stripped again before the call reaches the executor, which never sees it. See [Which project a call acts on](#which-project-a-call-acts-on).
- **`createCheckpoint` / `restoreCheckpoint`**, see [Checkpoints](#checkpoints).
- **The project tools**, see [The project and its media](#the-project-and-its-media).
- MCP metadata: `readOnlyHint` for the reads (`!isMutatingTool`), `listProjects` and `createCheckpoint`, and `destructiveHint` for `replaceTimeline`, the three `remove*` agent tools, `removeMedia` and `restoreCheckpoint`.

### The effect contract

The server's one resource, `openscreen://effects/contract` ([`effects-contract.ts`](../../electron/mcp/effects-contract.ts)), holds the full WGSL contract of `addEffect`: the inputs an effect reads, its parameters, the rules, the cost tiers and two examples. It is too long for a tool description and versioned with the contract; the instructions point to it. `effects-contract.test.ts` checks that it names every field of the compositor's prelude, and `shader_fx::tests::the_examples_of_the_mcp_contract_compile` compiles its examples. The code an agent writes is checked by `McpToolDeps.checkShaderEffect`, the compositor's `checkShaderEffect`, wired in `registerIpcHandlers` like `cameraSegmentation`; the in-app agent gets the same check through `ChatRunEnv`.

### The project's look

`setEditorSettings` ([`editor-settings-tool.ts`](../../electron/ai-edition/editor-settings-tool.ts)) writes every setting of the editor's look panes: background, frame, format, camera layout, cursor, `autoFocusAll` and `audioGainDb`. It takes a partial `EditorSettingsPatch` and applies it with `applySettingsPatch`, the editor's own write, plus what the panes do around a pick (a first fixed format fills the frame, an untouched camera roundness follows its shape, the camera framing is stored as size and pan). `setAspectRatio` is the same write for the format alone.

- **Validation.** Numbers are held to `SETTING_BOUNDS`, enums to the constant lists, and both wallpapers go through `parseStylePresetWallpaper`: a colour, a gradient, a bundled path or an inline PNG/JPEG, never `file://` nor a URL. The schema is strict, so a misnamed key is refused rather than dropped.
- **Read side.** `getCurrentDocument` adds `settings`, in the tool's own shape with data-URL wallpapers elided, and `settingsContext`: the formats on offer (`originalAspectRatios` from `collectNativeFormats`), `formatFill`, `hasTiltedZoom`, the bundled wallpapers, the cursor themes, `cameraSegmentation`, and `inactive`, each setting the editor hides in the current state with why. A write reports the same for the keys it set. The captions stay out of `settings`: `getCaptions` reads them and `setCaptionSettings` writes them, so no caption field has two owners.
- **Segmentation.** `McpToolDeps.cameraSegmentation` and the in-app agent's `ChatRunEnv` ask the compositor (`probeSegmentation`), wired in `registerIpcHandlers`; `openscreen mcp` inherits it with `mcpToolDeps`. Where nothing is wired it reads `null`, "not checked".
- **Style presets.** `listStylePresets` lists the editor's Style presets menu, built-in look first, each with its `look` and whether it is the project's look now (`sameStylePresetLook`, first match, as the menu lights one row). `applyStylePreset` applies one as the menu does, `stylePresetPatch` through `applySettingsPatch`: the look in one edit, never the content. The saved presets are read through `McpToolDeps.stylePresets` and the in-app agent's `ChatRunEnv.stylePresets` (`StylePresetService.list`, wired in `registerIpcHandlers`, inherited by `openscreen mcp`); where nothing is wired only the built-in one is offered, with a `warning`.

## What each transport tells its client

Every text a client reads must be true on the server that serves it, so the texts are composed rather than shared verbatim. `McpToolDeps.transport` (`"http"` or `"stdio"`) selects them:

- **Instructions** (`mcpInstructions`): the media tools' capability block (`mediaPreamble`), then the projects-and-checkpoints rules of the transport, then how long checkpoints live there, then `buildSystemPrompt`. The checkpoint rule is in both. Over HTTP the media block says a take goes through the app's recording bar and opens in the editor, and the rules speak of the editor and its undo stack; while **MCP edits** is off, a line says `startRecording`, `exportVideo` and `createProject` are refused too. Over stdio the media block says the takes land in the app's project list, and the rules say that calls go through the app while it runs (the open project live, with `Ctrl/Cmd+Z`), and to the files when it does not.
- **A newer OpenScreen** (`update-notice.ts`), stdio only, and only on an install that updates itself (a Store, Flathub, Snap or Nix copy is kept current by its package manager). A user who reaches OpenScreen only through an agent never sees the app's update button, so `openscreen mcp` looks the latest release up on GitHub in the background and caches the answer in `mcp-update-check.json`. A successful lookup holds the next one off for six hours; a failed one (offline, rate-limited) writes nothing, so the next session tries again. When the cache names a newer version, a line opens the instructions: tell the user once that the app shows an update button for it once they open it, and never update OpenScreen yourself. The process itself updates nothing: its stdout is the protocol, its lifetime is the client's, and the NSIS installer would end it. The lookup never holds the handshake back, so the session that finds a release says nothing and the next one does.
- **`buildSystemPrompt`** takes the transport's facts as options: `editsSetting` names the switch its consent block points to (the MCP server's **MCP edits**, not the in-app agent's **Agent edits**), and `canExport` drops "exporting" from its examples of a request with no tool, since both serve `exportVideo`.
- **Tool descriptions**: `projectId` is "omit it for the open project" over HTTP and "omit it only for the open project, while the app runs" over stdio. `startRecording` and `stopRecording` say how each server makes a take ([below](#the-media-tools)), and the paths of `exportVideo` and `getFrames` must be absolute over HTTP: the app has no working directory of the client's.
- **Messages**: no project to fall back on, a checkpoint required, an unknown checkpoint, edits turned off. Each has a version per transport, or exists only on the one that can produce it. The stdio versions are only met with no app answering, and say so.

The in-app chat agent keeps `buildSystemPrompt`'s defaults: its own switch, no export. The app's channel for `openscreen mcp` registers none of the media tools, only a `setPointerTrack` of its own ([below](#the-media-tools)), so its instructions have no media block: no agent reads them.

**Writes on the in-app server are a second opt-in.** MCP clients have their own **MCP edits** switch, `allowEdits` in `mcp-server.json`, **off by default** and independent of the in-app agent's **Agent edits** (`allowAgentEdits`). Turning the server on therefore grants read access only. The value is read on every call; while it is off every mutating tool and `setPointerTrack` are refused with the executor's `consent_required` payload naming **MCP edits**, `restoreCheckpoint` with its own refusal text naming it too, `startRecording`, `exportVideo` and `createProject` with theirs, and the consent block of the system prompt is in the instructions. It is independent because `allowAgentEdits` defaults to allowed and lives in the provider form, so a user with no provider configured could never have turned MCP writes off. Toggling it does not restart the server. `openscreen mcp` has no such switch: the client started it itself, and there is no other caller to keep out. Its calls forwarded to the app keep that: the runner takes `editsAllowed` per call.

**Recording and export wait for the same switch, with no setting of their own.** The settings model has two steps: the server on is read access, **MCP edits** on is a client changing things. A take captures the screen and creates a project; an export writes a file wherever the client says, over one already there. Both change things, more than an edit does, so both wait for **MCP edits**, whose label says so: *Allow MCP clients to edit your projects, record and export*. A third switch would split one decision, whether this client may act for the user, in two. `stopRecording` is not gated, so a take started before the switch went off can still end. `listSources` and `getFrames` only read, so the server being on is enough.

## Which project a call acts on

| `projectId` | In-app server | `openscreen mcp` |
|---|---|---|
| omitted | The project open in the editor, through the editor. With none open the call fails and points at `listProjects`. | While the app runs, forwarded: the same as the in-app server. Otherwise fails, asking for a `projectId`. |
| the id of the project open in the app's editor | The same: through the editor, never its file. The file is read first all the same (see below). | While the app runs, forwarded: the same. Otherwise refused ([the marker](#the-open-in-editor-marker)). |
| any other id | That project's file, through the process's one `DocumentService` (`getProjectForUpdate` → tool → `saveProjectIfUnchanged`). Works with no editor window at all. A write needs a checkpoint of that project first, and is refused while another process's editor holds it. | Same. |

The open project is never written to disk from here because the editor holds it in memory and saves it as a whole: a file edit under it would be overwritten by the editor's next save, and the editor would never show it.

## Where the document comes from

### The open project (in-app server)

The in-app agent is handed a document snapshot per chat turn. An MCP client has no turn, so each call reads the **live** document from the editor window, which owns it (`useProjectStore`, with its `revision`):

1. `EditorDocumentHost.snapshot()` sends `{op: "snapshot"}` on `ai-edition.mcp-request` to the editor; it answers `{document, revision}` (or `null` with no project open).
2. `runDocumentTool` runs against that document.
3. If the tool changed it, `apply(document, revision)` sends it back; the editor applies it through `applyAgentDocumentIfCurrent` — the same revision-guarded apply an in-app chat turn uses — so it is saved and becomes **one undo step**.

A user edit that lands between 1 and 3 moves the revision and the apply is refused as a conflict; the client is told to re-read. The renderer also compares the project id, because the revision counter restarts at 0 when a project closes and a quick switch to another project could otherwise match. Calls are serialised in the main process so two of them never interleave.

Only the webContents that registered on `ai-edition.mcp-host` is asked, and only its replies count. An editor that unmounts or is destroyed stops being asked. A request unanswered for 30 s resolves to "no project" (reads) or `timeout` (writes, reported as "did not confirm", not as a failure, since the save may have landed).

`openscreen mcp` builds the same `EditorDocumentHost`, but no editor window ever exists in that process, so its snapshot is always `null`: it reaches the app's editor by forwarding the call to the app.

### Any other project

Read with `DocumentService.getProjectForUpdate` (`getProject`, migrated and relinked like any open, plus a version) and, if the tool changed it, saved with `saveProjectIfUnchanged` — the same instance every other save in the process goes through. Reads and saves of one project share its queue, so a read returns only once every read and save asked for before it is done.

A call naming a project reads its file **before** asking the editor for a snapshot. An editor open of that project already under way has then returned, and the editor installs what it read before it answers, so the snapshot shows the project and the call goes through the editor.

Before the save, the runner refuses, in this order and with nothing written:

1. **Another process's editor holds the project** ([the marker](#the-open-in-editor-marker)). That editor would save over the edit.
2. **The project has no checkpoint** in this server's memory. An edit to a file is on no undo stack, so the checkpoint is its only way back ([Checkpoints](#checkpoints)).
3. **The project changed since the call read it.** There is no revision to guard a file with, so the save is refused with "NOT applied … re-read, then retry" when, since the read:
   - **anything read the project.** This is the editor opening it: from that read on it holds a copy without the MCP edit, and its next save would drop the edit without a word. A snapshot cannot see this in time, since the editor installs what it read only after the read returns. `DocumentService` counts every read and save of a project instead. The client's retry, with the same `projectId`, then goes through the editor. The open-file dialog never saves back a project's own file: it loads that project by id (`storedProjectId`), a read like any other.
   - **anything saved it, or its file changed.** The file must still be, byte for byte, the one the tool ran against. This also covers the other process, a writer outside the app (a sync tool, a restored copy) and a delete.

The check runs inside the project's queue, so nothing in the process reads or saves the project between the check and the write.

### The open-in-editor marker

When no app answers its channel, `openscreen mcp` cannot ask the app's editor anything, so the app says which project its editor holds: the editor sends the project id on `AI_EDITION_OPEN_PROJECT_CHANNEL`, and `DocumentService.markOpenInEditor` writes `.open-in-editor.json` (`{pid, projectId}`, temp file then rename) in the projects folder. Only the window that set it clears it, on closing the project or on being destroyed. `projectOpenInEditor()` reads it back and ignores a marker whose `pid` is no longer running, so an app that crashed blocks nothing. The runner checks it just before any write to a file; `listProjects` reports the project as `open`.

An edit refused this way is answered with `ProjectOpenInEditorError`'s message: the editor could not be reached, so retry, and if it is refused again, close the project in the app, or restart or update it. It takes an app that is alive but not answering, or one that predates forwarding.

## Checkpoints

A client chains several edits in one turn, and each is its own undo step, so reverting a turn by hand means one Ctrl+Z per call, interleaved with whatever the user did meanwhile. `createCheckpoint` saves the document in the server's memory and returns a `checkpointId`; `restoreCheckpoint` hands that document back as the call's new document. On the project open in the in-app server's editor it goes through the same revision-guarded apply, so the whole revert is **one undo step** the user can itself undo. The server instructions tell the client to checkpoint before a series of edits.

- They take `projectId` like every tool, so a project that is not open has them too: the checkpoint is read from its file, and the restore is saved to it with the same guards as any edit. That restore is not one undo step, since nothing holds the project's history.
- **A project that is not open cannot be edited without one.** Ctrl+Z cannot reach an edit to it, so a write there is refused until a checkpoint of that project is in memory, and the client is told to call `createCheckpoint` first. Over stdio that is every project. `stopRecording` creates one for each new take and returns its id.
- **They cover the cursor sidecar.** `setPointerTrack` rewrites `<video>.cursor.json`. Before the runner writes a sidecar, it keeps the file's previous content (or its absence) in every checkpoint of that project that has none for it yet; a restore writes those back, and deletes a sidecar the take never had. A restore is itself such a write, so each checkpoint gets back its own state whatever order they are restored in.
- A restore is a write: refused while **MCP edits** is off, and refused when the checkpoint belongs to another project than the one the call acts on. That message names the checkpoint's `projectId`: restoring a closed project's checkpoint takes it explicitly.
- It discards every edit since the checkpoint, the user's included. The tool description says so. A transcript an asset gained since the checkpoint is kept, where the checkpoint had none for it: it is the media read, not an edit (`keepTranscriptsMadeSince`).
- **Lifetime.** Checkpoints live in the runner's memory, the 20 most recent. In the app that is one runner (`createToolRunner`, built in `registerIpcHandlers`), shared by the in-app server and every forwarded `openscreen mcp` call; a restart of the in-app server keeps them, and they are lost when the app quits. An `openscreen mcp` with no app answering keeps its own, lost when the process exits, which it does when the client disconnects. The unknown-checkpoint message says which. The in-app agent does not need them: its whole turn is a single apply.

## The project and its media

Three tools of the runner's own ([`project-tools.ts`](../../electron/mcp/project-tools.ts)) edit what the agent's tools cannot reach: the project's name and its media. They take `projectId` and go through the runner like any edit, so the project open in the editor changes there, live and one undo step, any other project needs a checkpoint first, and **MCP edits** gates them. The app's channel serves them, so `openscreen mcp` forwards them to the running app like any document call. The in-app agent does not get them: it has no file on disk to name.

- **`setProjectInfo`** sets `project.title`, trimmed and never empty, as the editor's name field commits it.
- **`importMedia`** files a video or audio file into `assets`, through the same `documentWithAsset` as `DocumentService.addAsset`: an audio file never claims the primary slot, a video claims it only when the project has none. Before the runner reads the project, the path is checked (absolute, a file, an extension `addAsset` accepts for the kind) and measured with the hidden-window probe (`openVideo`, hidden-video.ts), so the slow probe never holds a snapshot open. A probe that fails is not fatal, as in the editor: the asset has no `durationSec` and the editor measures it once it opens the project. In the app, `approveMedia` grants the file to the renderer, as picking it would, so the editor can play what a client imported into the project it has open. The kind defaults to the extension: audio for an audio-only one, video otherwise. The file lands in the media, not on the timeline: `addAudio` plays an audio file. An image (`.png`, `.jpg`, `.jpeg`, `.webp`) is filed as a silent video of it, `holdSec` long (5 s by default, 0.5 to 60): `makeStill` (`electron/media/stillClip.ts`) encodes it once with the bundled ffmpeg into the recordings folder's `stills` subfolder, and the asset is an ordinary `video` whose file ends `.still.mp4` (`isStillAsset`), so no schema change and no new render path. Transparent pixels become black, an image past 3840x2160 is scaled down, and a clip of it cannot outlast the hold. Without an ffmpeg the import is refused with the reason.
- **`removeMedia`** drops an asset with `documentWithoutAsset`, `DocumentService.removeAsset`'s own change, but refuses while a clip or an audio track still uses it, naming them: removing footage the timeline plays is a `removeClip`, not a side effect. The file on disk is never touched.

**Deleting a project is left out on purpose.** It cannot be undone, no checkpoint holds a deleted file, and nothing an agent makes needs it. The user deletes projects in the app.

## Transcription

`transcribe` runs the on-device Whisper on one asset and stores its transcript, which `getTranscriptWords`, `removeWords` and the captions read. A take from `stopRecording` has none until it runs; the editor makes one on its own when it opens a project.

- **Outside the queue.** Whisper takes minutes, so the runner does not hold its queue for it: other calls go on, and only the landing is queued, as a `RunnerEdit` on the project as it is by then (`applyTranscriptionResult`: the transcript replaced, the word corrections that still match carried over, a remembered failure cleared, as the editor's queue lands one).
- **The project open in an editor of this process** goes to that editor's own queue (`McpDocumentHost.transcribe` → `ensureTranscript`): a job already queued or running for the asset is waited for, never doubled. The host waits up to an hour, and answers at once when the editor goes away.
- **Any other project** runs `SttManager.transcribe` in this process with the asset's path and the project's vocabulary as Whisper's prompt, one MCP transcription at a time. No runner window is needed: the engine and its ffmpeg decode already live in the main process. The renderer's own decode, the editor's fallback for an install with no ffmpeg, is not available there.
- **Without `language`** a transcript already there is returned unchanged; with one (or `auto`) the asset is transcribed again.
- **Failures** are classified as the editor classifies them (`classifyTranscriptionError`), and a deterministic one (no audio, unreadable codec) is remembered on the asset (`withTranscriptionFailure`).
- **No checkpoint is needed** on a closed project, since `restoreCheckpoint` keeps the transcript anyway.
- **Forwarded** from `openscreen mcp` to the app like every tool, with a 65-minute timeout instead of 90 s, and never run again locally after a lost answer. With no app, `openscreen mcp` transcribes in its own process and stops the Whisper helper before it exits.

## The media tools

`createMediaTools` builds the tools that make a video around the edits, once per server, and `createOpenScreenMcpServer` registers them. Both servers register the same tools, from the same code; `waitForRecording` observes the GUI only on the in-app HTTP server. Over stdio it returns an unsupported-tool error explaining which server to connect to. Their state (the take running, the export running, each take's start time, each project's last export) lives in what `createMediaTools` returns, so the in-app server, which builds a fresh `McpServer` per request, keeps it across requests and across a restart of its port. They share the runner the document tools use: the app's one runner in the app, the routed one of `stdio-server.ts` over stdio, so their document calls go to the app while it runs.

What differs between the two servers is who records, handed in as a `TakeRecorder`:

| | In-app server | `openscreen mcp` |
|---|---|---|
| Recorder | `createAppRecorder` (app-recorder.ts) | `runnerRecorder` (media-tools.ts) |
| `startRecording` | Points the recording bar at the request, as the editor's Record mode does before it hands over: the source, picked from the list `listSources` shows (`pickRecordingSource`, as `openscreen record`), and the microphone, camera, system audio and cursor mode in the recording prefs (`takePrefs`; a device named by the client is looked up in the same list, for its id beside its name). Then hands over as the editor's Record button does (`start-new-recording`): the editor closes, the HUD starts the take with its countdown. Returns once `set-recording-state` says it records. Refused while the editor has unsaved changes, since the editor closes. Where the system's picker owns the choice (the Linux portal, Apple's picker on macOS 15.2+), the request picks nothing: that picker asks the user. | A hidden `cli-record` runner of its own process, as `openscreen record`, with the same request (`CliRecordRequest`: source, microphone, camera, system audio, cursor mode). |
| `stopRecording` | Presses the HUD's Stop, as the tray does. The HUD saves the take and hands it to the editor (`set-current-recording-session`), which imports it as for any take: one clip, measured, and the zooms on its clicks when Record mode's *Auto-zoom after recording* is on. The recorder waits for the editor's document to hold the take with its real length, then for its revision to hold still for 1.5 s, and returns that project, open in the editor. A `title` is applied through the editor. | Stops the runner and makes the project here (`createProjectFromVideo`): a fresh id no editor can hold, the zooms planned from the clicks, and the webcam, when one was recorded, linked to the take's asset as the editor links it (its offset and size). |
| The user's settings | The source, microphone, camera, system audio and cursor mode the user had (`TAKE_PREF_KEYS`) come back once the take is captured, or as the app quits mid-take. A request that fails before the take changes none of them. | Untouched: the runner never saves them. |

### Waiting for a user-controlled take

On the **in-app HTTP server**, `waitForRecording({ timeoutSec: 300 })` observes the
current take, whether the user or `startRecording` began it. It never starts or stops
capture. `timeoutSec` is an integer from 1 to 3600, default 300; configure the client's
own tool-call timeout to be longer. The server's existing bearer token, Host and Origin
checks apply. Observation is read-only and works with **MCP edits** off.

- With no active take (recording or saving), the call immediately returns `isError`.
  It does not return the last recording or wait for the next one. Call it after the
  HUD starts recording; the countdown is not an active take.
- `RecordingCompletion` (`electron/mcp/recording-completion.ts`) binds each wait to
  the recording ID reported by the capture path. A new take, or Cancel/Restart at
  the HUD, fails waits on the old one. An imported project cannot finish a wait.
- Capture finalizes the files and cursor sidecar before publishing the recording
  session. The editor then acknowledges that specific session's project after its
  real duration and automatic-zoom writes have settled. The main process reads the
  saved project and verifies its measured clip and nonempty screen/camera files.
  Unlike `stopRecording`'s quiet-period check, this acknowledgement is explicit.
- Success uses `stopRecording`'s result builder: `projectId`, `checkpointId` (null
  if checkpoint creation fails), `videoPath`, `durationSec`, `recordingStartedAt`,
  `autoZooms`, and optional `warnings`. It does not wait for transcription or export.
- Save/import failures and discarded takes return tool errors. A missing duration
  or unfinished auto-zoom save cannot produce a success; the wait can time out.
- Timeout, MCP cancellation, HTTP disconnect, and server shutdown remove only that
  wait's timer, listener and abort subscription. They leave the recording running.
  Several clients may wait independently on the same take, each with its own timeout.
  A timed-out caller can retry while that take is still recording or saving.

The completed take releases the app recorder's claim. A client that used
`startRecording` and then waited for the user's stop can start another take without
an extra `stopRecording` call. The acknowledgement is an internal renderer-to-main
IPC message, not an MCP notification or a command hook.

Then both servers carry on alike:

- `stopRecording` creates the take's checkpoint through the runner, and records when the take started, by its video, for `setPointerTrack`.
- `setPointerTrack` gives a script-driven take a pointer track and plans zooms on its clicks. `pointerTrackEdit` computes the new sidecar and the zooms from the project the runner read, writes nothing itself, and hands both to the runner as a `RunnerEdit`. The runner then applies the same refusals as any edit (another process's editor, no checkpoint, a project changed mid-call) before writing anything, saves the project, and only then writes the sidecar, keeping its previous content for the checkpoints. Every refusal comes back as the tool's own text result. A sidecar write that fails after the save is reported as a partial edit: the project was saved, the pointer track was not. A `RunnerEdit` is a closure and cannot be forwarded, so the call carries what the edit needs (`events`, `takes`, each take's start time by video, and the client's `recordingStartedAt` when it gave one): the app's channel serves `setPointerTrack` with those args and runs `pointerTrackEdit` in its own runner. That is the channel's own registration, not the in-app server's tool: the takes of `openscreen mcp` are known to it alone.
- A video no take recorded, such as a capture a script made frame by frame and gave to `createProject`, has no start time on the server. The client passes `recordingStartedAt` on the clock of its events' `at`, and it wins over a take's own start when both exist. Without either, `pointerTrackEdit` refuses and names the parameter.
- `exportVideo` renders in a hidden `cli-export` runner, the same in both processes: in the app, `listSources` and `exportVideo` run the CLI's runners (`createRunnerHost` with `createRunnerWindow`), whose IPC the app registers on first use. The runner reads the project by id (`CliExportRequest.projectId`, the editor's own `aiEdition.get`), not by path: opening a file by path moves the main process's current project and recording-session slot, which in the app is the hand-off from the recorder to the editor.
- `exportVideo` takes the Export dialog's options and choices: `quality` and `fps` (24, 30, 60) for an MP4, `gifFrameRate`, `gifSize` and `gifLoop` for a GIF, the dialog's defaults when left out. An option of the other format is refused rather than ignored. Hiding the desktop icons is not a `startRecording` option: the HUD has no such control, so it follows the user's Record mode setting on both servers. Nor are the CLI's `--auto-zoom` and `--audio`: zooms and a voiceover are edits of the project, and an export that added them would not be the project `getFrames` maps through.
- `exportAudio` (#1280) is the same runner with `format` `wav` or `m4a`: `CliExportRunner` renders the MP4 beside the output (`audioRenderPath`, removed by `createRunnerHost` once the run reports) and `extractAudio` takes its audio stream out, so the file is the MP4's own mix, not a second mixer's. With `audioId` (`CliExportRequest.audioTrackId`, the CLI's `--track`), `isolateAudioTrack` keeps that track's fragments only, the clips render with `hasAudio: false` and the click sound is dropped: the track alone, where the export places it. There is no option to replace the take's sound for the whole programme: the document has no such switch (the take's gain is bounded at ±12 dB), and an export option would make a file the project does not describe.
- `exportCaptions` writes the captions to a `.srt` or `.vtt` with no runner (`captions/subtitleFile.ts`): the cues the burn-in draws (`deriveCaptionCues`, whether or not the captions are on), each edge projected onto the export's clock with `projectRawTimelineSecToPlayback`, the exporter's own projection through trims and speed regions. `language` picks a translation layer, `null` the transcript's words, omitted what the captions show. A project with no words on its caption lane is refused and nothing is written. **MCP edits** gates it, as it gates the other exports.
- `exportVideo`, `exportAudio`, `exportCaptions`, `getAudioReport`, `getFrames`, `getContactSheet` and `getBeforeAfter` read projects; they write none. Over HTTP their paths must be absolute.
- `getFrames` with a `projectId` reads the project's last export while it is current. With no export, or one the project changed after, it renders the frames from the project instead (`renderFrames` in the addon, through the export's own walk), so an agent checks an edit without exporting. See [docs/shader-effects.md](../../docs/shader-effects.md), E.4.
- `getFrames` and `getContactSheet` find their frames the same way (`shotsOf`): explicit `atSec`, or `count` of them, spread over the whole video or from `startSec` to `endSec`, both ends shown. What differs is what they do with them.
  - `getFrames` returns each frame as an image, 1280 pixels wide at most. With a `region` it asks for the frame at its own size instead and returns that part of it, so a client reads small text or checks an edge at the export's resolution.
  - `getContactSheet` asks for the frames at the width of a tile and lays up to 36 of them on one image, each with its time in its corner ([`contact-sheet.ts`](../../electron/mcp/contact-sheet.ts)). One image is what a client pays for the rhythm of a whole film, or for a zoom or a cut frame by frame.
  - The pixel work (decoding a frame, cropping it, encoding the sheet) is Electron's `nativeImage` ([`frame-images.ts`](../../electron/mcp/frame-images.ts)), handed to the tools as `images` so they still import no `electron`. The layout and the labels are plain code on pixel buffers, with a small built-in font for the times: no canvas, no window and no dependency.
- `getBeforeAfter` shows what a series of edits changed: up to six moments, each rendered twice through `renderProjectShots`, once from a checkpoint's document and once from the project as it is, and laid in pairs on one sheet. `changedRegion` then compares each pair pixel by pixel and reports the share that changed and the box around it, in fractions of the whole frame: the `region` `getFrames` takes, so a client goes from "something moved" to reading it at full resolution in one call. It needs the addon's `renderFrames`: an export shows one state only. A checkpoint's side is its document rendered today: the pointer track is a file beside the video, read as it is now on both sides, so a `setPointerTrack` made since shows through the zooms it added and not through the pointer.
  - The checkpoints are the tool runner's, and while the app runs they are the app's. The tool reads one through the runner's own `readCheckpoint` (`READ_CHECKPOINT_TOOL`), which no client is served: the app's channel registers it, so `routeToApp` forwards the read where the checkpoint lives. Against an app too old to serve it the read runs locally and answers that the checkpoint is unknown.
- `getAudioReport` is how a client checks a mix it cannot hear. It renders the project's audio to a temporary WAV through `exportAudio`'s own path, so what it measures is the MP4's mix, then removes the file. [`audio-report.ts`](../../electron/mcp/audio-report.ts) reads it in chunks and measures the integrated loudness (ITU-R BS.1770-4 with the EBU R128 gates), the true peak on a signal oversampled four times, and every stretch of half a second or more under -60 dBFS. The stretches are in the export's seconds; the tool maps them back to ruler seconds (`rulerSecOf`), the clock of every other tool. It is not gated by **MCP edits**: it writes nothing a client can reach.
- `createProject` makes a project with `DocumentService.createProject`, so it starts in the look new projects take (the preset marked for them, else the last edited project's), as the editor's New does. With a `videoPath` it lays the video out with `createProjectFromVideo`, the path a stdio take goes through: one clip, measured, and the zooms on its clicks when a pointer track sits beside it. Either way it returns a checkpoint, as `stopRecording` does, so the client can edit the closed project at once. It runs where the media tools run (in the CLI process for `openscreen mcp`): a new project is one no editor holds. **MCP edits** gates it.

## `openscreen mcp` and the running app

The stdio server (`openscreen mcp`, [`stdio-server.ts`](../../electron/mcp/stdio-server.ts)) is a process apart from the app. **When the app runs, it is the authority** (#1174): `listProjects`, every document tool, the project tools, both checkpoint tools and `setPointerTrack` are forwarded to it, and the app runs them through the same runner as the in-app server. The project open in the editor is then edited through the editor, live and one undo step per call, and checkpoints live in one place. The other media tools (record, export, `getFrames`, `listSources`, `createProject`) stay in the CLI process.

- **Channel.** MCP itself, over a Windows named pipe (a fresh random name per launch) or a Unix socket (`<userData>/mcp.sock`, mode 0600). The app serves `createOpenScreenMcpServer` on it, `openscreen mcp` is its client and forwards each `tools/call` unchanged. The handshake lists the app's tools, so a tool an older app lacks runs locally.
- **Discovery.** Once listening, the app writes `<userData>/mcp-app.json` (`{ pid, endpoint, token }`, mode 0600) and removes it as it quits. `openscreen mcp` shares that userData and reads the file on each call it is not connected for: the app starting or quitting mid-session is picked up on the next call. A file whose pid is dead, or whose endpoint does not answer within 3 s, is a crashed app's and is ignored.
- **Trust.** Every connection must first send the token from that file, or it is dropped. Node cannot set a named pipe's DACL, and the default one lets any user open it read-only; the token, in a file inside the user's profile, is what limits the channel to the current user. Any process of that user can connect, which grants nothing new: it could run `openscreen mcp` itself. So calls over the channel edit as `openscreen mcp` always did, whatever the in-app server's **MCP server** and **MCP edits** switches say: those guard the HTTP port, a door a web page or another tool could knock on.
- **Fallback.** With no app, or one that does not answer, the calls run in the CLI process on the files, as before. The project a live app's editor holds is then still refused (#1138): the app's `.open-in-editor.json` marker says so, and the refusal asks to retry, close the project, or restart or update OpenScreen.
- **Never twice.** A call the app received but did not answer within 90 s (65 minutes for `transcribe`), or whose connection dropped, is not run again locally unless it is a read: the client is told the outcome is unknown and to re-read. The connection is dropped, so a hung app does not hold later calls.
- **Checkpoints do not cross over.** One made while the app answered lives in the app and is gone once it quits; one made while no app was reachable (before the call was sent) lives in the CLI process and is unknown to the app. A `createCheckpoint` the app received but never answered creates none here: it gets the unknown-outcome error like any other write. Either way the restore says the checkpoint is unknown, and an edit to a closed project asks for a new one.

## Transport and security

**In-app server (HTTP)**

- Streamable HTTP, **stateless**: a fresh `McpServer` + transport per request, the SDK's documented shape for a server that keeps no session state. The runner, and so the checkpoints, and the media tools' state live as long as the app.
- Bound to `127.0.0.1` only, endpoint `/mcp`, default port 47821 (configurable, 1024–65535).
- Every request needs `Authorization: Bearer <token>`, compared in constant time. The token is 32 random bytes, stored with `safeStorage`, and read only once the server is enabled, so users who never enable it never meet a Keychain prompt for it. Regenerating it restarts the server, so the old one stops working at once.
- The `Host` must be `127.0.0.1:<port>` or `localhost:<port>`, and a request carrying any other `Origin` is refused — this blocks a web page from reaching the server through DNS rebinding.

**`openscreen mcp` (stdio)**

- One `McpServer` on the process's stdin/stdout for the whole session. It exits when stdin ends, closes or errors, whichever the client's pipe reports.
- No port and no token: only the client that launched the process can talk to it, with the user's rights, as it would run `openscreen record` or `openscreen export`. Its own channel to the app is described [above](#openscreen-mcp-and-the-running-app).

**What is counted**

- Each call a client makes is counted by its tool's name, for the daily usage ping to carry (`countToolCall` in [`usage-ping.ts`](../../electron/usage-ping.ts)). `McpToolDeps.onToolCall` is told the name from one wrapper around `registerTool` (`countingToolCalls`), so the document tools and the media tools are counted alike. Nothing of the call is passed: no argument, no path, no result. The name is checked against the shape of a tool name before it is stored.
- A call is counted once, where the client made it. The app's channel for `openscreen mcp` has no `onToolCall`: that process counted the call itself.
- The opt-outs are the ping's own: the tray's **Send Anonymous Usage Count**, `DO_NOT_TRACK`, CI and development builds count nothing, and unticking the tray's box drops what was counted. The counts ride the ping that already goes out, so counting adds no connection.
- The website's FAQ and privacy policy list this payload. A change to it changes them, in every language.

## Lifecycle

`registerIpcHandlers` builds the `McpController` and the in-app media tools with their recorder (it is where the agent's own dependencies — the cursor reader, the LLM config — live, and the recording handlers the recorder listens to) and returns it; **`main.ts` starts it**, and hands `registerIpcHandlers` the editor's unsaved-changes flag that `startRecording` checks. The headless CLI shares `registerIpcHandlers` and must never bind the port a running app is listening on, and a bench run has no use for it, so neither calls `startIfEnabled`. `main.ts` also opens the channel for `openscreen mcp` (`serveAppChannel`), always, and closes it on `will-quit`. `openscreen mcp` reuses the same dependencies (`mcpToolDeps`) with `transport: "stdio"` and edits always allowed.

## Connecting a client

The settings section shows both commands for the in-app server with the real URL, and copies them with the real token:

```sh
claude mcp add --transport http openscreen http://127.0.0.1:47821/mcp --header "Authorization: Bearer <token>"

export OPENSCREEN_MCP_TOKEN=<token>
codex mcp add openscreen --url http://127.0.0.1:47821/mcp --bearer-token-env-var OPENSCREEN_MCP_TOKEN
```

For `openscreen mcp`, the client starts the executable itself:

```sh
claude mcp add openscreen -- "<executable>" mcp
codex mcp add openscreen -- "<executable>" mcp
```

## Known gaps

- **`openscreen mcp` records in its own process, app or no app.** Only its document calls are forwarded; its takes, exports and frames stay in the CLI process, and its take lands in the project list rather than in the editor. The in-app server is the way to record through the app's recording bar.
- **`stopRecording` considers an in-app take ready by a quiet period.** The editor lays a take out in several saves and says none of them is the last: the recorder waits for its revision to hold for 1.5 s. A save later than that (a slow auto-zoom pass) lands after the checkpoint, so `restoreCheckpoint` takes it back with the client's edits.
- **No Ctrl+Z for edits to closed projects.** Their undo is the checkpoint the write requires, which lives in memory: it is gone once its server goes away or 20 newer ones push it out, and the edits stay.
- **An editor that stops answering looks closed.** A snapshot unanswered for 30 s reads as "no project open", so an edit naming the project that editor holds would go to its file, and the editor's next save would drop it. It takes a renderer hung for 30 s.
- **No project deletion**, on purpose ([above](#the-project-and-its-media)).
- **An imported recording comes without its camera.** The editor's import links the webcam an OpenScreen recording was made with (`find-recording-camera`); `importMedia` and `createProject` do not, so the camera of a recording imported over MCP is not in the project.
- **A transcription reports no progress.** `transcribe` answers once Whisper is done, which can outlast a client's own tool timeout on a long recording. In the app, the editor cancelling its own run (a regenerate in another language) also stops an MCP run of the same engine, which then reports a failure.


## Layout editing

The shared tool registry exposes `addLayoutChange(timeSec, preset)`,
`setLayoutPreset(layoutId, preset)` and `moveLayoutBoundary(layoutId, timeSec)`.
`getCurrentDocument` and write results expose `layoutSegments` with logical IDs,
RAW timeline bounds and presets. `removeModifier` removes a change and extends its
predecessor; the first passage is protected. Presets are picture-in-picture,
dual-frame, vertical-stack, camera-only and no-webcam. Camera presets require linked
camera footage. A temporary passage needs a change at its start and another at its end.
`setEditorSettings.webcamLayoutPreset` applies to the whole video; use the passage
tools for a local edit. Compatibility Full Camera executor aliases are not advertised.

HTTP and stdio obtain schemas and descriptions from `TOOL_ARG_SCHEMAS` and
`TOOL_DESCRIPTIONS`. Both call `runDocumentTool` and `executeAgentTool`; the shared MCP
runner checks mutation consent with `isMutatingTool` before executing a write. The MCP
HTTP tests exercise a real client/server add/move/set/read/remove cycle, compare the
document and native scene with the UI's shared mutations, verify the preset enum and
mutation annotations, and refuse all three layout writes when MCP edits are disabled.
