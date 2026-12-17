---
name: openscreen-avatar
description: Set up the user's personal OpenScreen Avatar (with explicit consent) and generate talking-presenter clips or per-clip timed avatar timelines with automatic silent Idle Loops via OpenScreen's MCP tools (`getAvatarStatus`, `configureAvatar`, `ensureAvatarIdleLoop`, `generateAvatarTimeline`, `generateAvatarClip`, `switchClipCameraSource`). Use whenever the user asks to include their avatar, add a talking head, generate an intro/outro presenter, or narrate a demo with their cloned voice and face.
---

# Personal Avatar & Talking-Presenter Videos with OpenScreen

OpenScreen stores **one single personal Avatar** locally on the user's machine (`portrait` + optional 15s `voice_sample`, powered by `fal.ai` Pipeline B: **OmniHuman v1.5** at 1080p by default, with **Kling Avatar v2 Pro** and **Creatify Aurora**).

Use this skill whenever the user asks for a demo or video featuring their avatar (*"fais-moi une démo avec mon avatar"*, *"add an intro with my avatar"*, *"narrate this screen recording with my presenter"*).

## 1. Always check avatar readiness first

Call `getAvatarStatus` (read-only, never triggers recording or charges credits):

- **`ready: true` & `falKeyConfigured: true`:** Proceed directly to step 3 (`generateAvatarClip`). Mention briefly whether their cloned voice (`hasVoiceSample: true`) or a preset voice will be used.
- **`falKeyConfigured: false`:** Ask the user to add their `fal.ai` key in OpenScreen (**AI Settings → Voice & Lip-Sync**) and wait for confirmation.
- **`ready: false`:** Follow step 2 with **explicit user consent**.

## 2. Consent-first Avatar setup (NEVER record silently)

**Never start the webcam or microphone without the user's explicit action.** When `ready: false`, present the two clean options clearly in plain language:

1. **Guided 15-second capture in OpenScreen's Avatar Studio (Recommended):**
   - Ask the user for permission, then call `configureAvatar({ openStudio: true })`.
   - OpenScreen opens **AI Settings → Avatars** with the live camera preview and a 2-sentence script (`captureScriptEn` / `captureScriptFr` from `getAvatarStatus`).
   - Tell the user: *"J'ai ouvert le studio Avatar dans OpenScreen. Place-toi face caméra, clique sur **Record Avatar (15s)** et lis les deux phrases affichées — dis-moi dès que c'est enregistré !"*
   - Wait for the user to confirm, then call `getAvatarStatus` again to verify `ready: true`.

2. **Use existing local files:**
   - Ask the user for:
     - the path to a clear front-facing portrait photo (`PNG`, `JPG`, or `WebP`), and
     - optionally the path to a clean 10–15 second voice sample (`WAV`, `MP3`, or `M4A`) so OpenScreen clones their own voice.
   - Call `configureAvatar({ portraitPath, voiceSamplePath })`, then verify `ready: true`.

## 3. Generate & compose per-clip avatar timelines and clips

Always create a checkpoint first (`createCheckpoint`) on closed projects. All camera-source avatar operations are **strictly per-clip (`clipId`)** and preserve any filmed webcam + microphone + transcript for instant reversible switching (`switchClipCameraSource`):

- **Timed per-clip script narration with automatic Idle Loops (`generateAvatarTimeline` — Recommended for screen demos!):**
  - Pass `clipId` and `segments: [{ startSec, text }, ...]` (timestamps in seconds from the start of that clip).
  - OpenScreen automatically creates the reusable silent `idle_loop.mp4` once if missing (or call `ensureAvatarIdleLoop` upfront), renders every speech cue (auto-chunking & stitching any long speech at natural silence troughs without downgrading 1080p!), composes the full clip-length avatar video with smooth Idle Loops before/between/after cues, replaces the clip's mic audio cleanly on `camera_track`, and syncs the clip's transcript & captions to exact cue timestamps.
- **Animate from an existing clip's real recorded microphone audio (`generateAvatarClip` with `fromClipAudio: true`):**
  - Zero TTS synthesis: animates the user's portrait directly to match `targetClipId`'s recorded voice as its SSOT `camera_track`.
- **Standalone intro / outro beat (`generateAvatarClip`):**
  - `mode: "prepend_clip"` (hook/intro at start) or `mode: "append_clip"` (closing beat/outro at end).
- **Switch camera source reversibly (`switchClipCameraSource`):**
  - Toggle `source: "recorded"` ↔ `"avatar"` on any `clipId` to flip webcam video, mic/avatar audio, and transcript/captions atomically.

### Practical pacing & quality tips
- Prefer `generateAvatarTimeline` with natural pauses between beats so the avatar breathes silently in its reusable Idle Loop while screen actions play out, keeping fal.ai spend strictly on spoken words.
- Long segments exceeding a model's single-call ceiling (e.g. 26s @ 1080p on OmniHuman v1.5) are automatically silence-chunked and last-frame stitched at full resolution.
- Remember the **`prompt`** field only guides visual lighting/framing/subtle mood — **never** put spoken lines in `prompt` (all speech goes in `segments[].text` or `script`).
- After placing the clip, inspect the result with `getFrames` before exporting, just like any other edit in `openscreen-demo`.
