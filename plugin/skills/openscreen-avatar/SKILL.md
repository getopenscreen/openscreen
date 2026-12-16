---
name: openscreen-avatar
description: Set up the user's personal OpenScreen Avatar (with explicit consent) and generate from-scratch talking-presenter clips (intro, outro, narration, or screen-only presenter overlay) via OpenScreen's MCP tools (`getAvatarStatus`, `configureAvatar`, `generateAvatarClip`). Use whenever the user asks to include their avatar, add a talking head, generate an intro/outro presenter, or narrate a demo with their cloned voice and face.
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

## 3. Generate & compose avatar clips (`generateAvatarClip`)

Always create a checkpoint first (`createCheckpoint`) on closed projects, then call `generateAvatarClip`:

- **Standalone intro / outro / talking beat:**
  - `mode: "prepend_clip"` (hook/intro at start) or `mode: "append_clip"` (closing beat/outro at end).
  - OpenScreen generates cloned speech + talking-presenter MP4 atomically, adds the clip to the Main Clip Track, and pre-populates its transcript words so captions work immediately (no Whisper pass needed).
- **Presenter overlay over a screen-only recording (no webcam recorded):**
  - **From a new script:** `mode: "camera_overlay"` with `script` and `targetClipId` — synthesizes voice + animated presenter video, attaches video to `camera_track`, synced WAV voiceover to `audio_tracks`, and enables `picture-in-picture` layout.
  - **From the clip's existing recorded microphone voice (zero TTS):** `fromClipAudio: true` with `targetClipId` (no `script` required) — animates the user's portrait directly to match their real recorded narration as `camera_track`!
  - Both are **100% layout-agnostic**, so you can switch smoothly between `picture-in-picture`, `camera-only`, `dual-frame`, and `no-webcam` using OpenScreen's normal layout tools!

### Practical pacing & quality tips
- Keep each avatar beat crisp (**5 to 25 seconds** per clip): best facial expressiveness and stays within OmniHuman v1.5's 1080p sweet spot (clips over 28 s automatically step down to 720p).
- Remember the **`prompt`** field only guides visual lighting/framing/subtle mood — **never** put spoken lines in `prompt` (all speech goes in `script`).
- After placing the clip, inspect the result with `getFrames` before exporting, just like any other edit in `openscreen-demo`.
