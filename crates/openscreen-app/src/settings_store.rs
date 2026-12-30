//! Native persisted configuration & runtime probing for AI / LLM, STT (Whisper),
//! TTS / HeyGen providers, bundled assets, ONNX Runtime, and FFmpeg discovery.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use openscreen_core::secrets::{
    resolve_provider_api_key, AudioConfig, CredentialSource, LlmConfig, McpSettings, SecretStore,
    SecretString, AUDIO_CONFIG_FILE, LLM_CONFIG_FILE, MCP_SETTINGS_FILE,
};
use openscreen_core::stt::{
    resolve_model_paths, verify_sha256_file, SttModelSpec, SILERO_VAD_MODEL, STT_MODELS,
    WHISPER_MODEL,
};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const TTS_CONFIG_FILE: &str = "tts-config.json";
pub const RECORDINGS_LOCATION_FILE: &str = "recordings-location.json";

/// Legacy LLM provider specs retained for persisted-settings backwards compatibility.
pub const LLM_PROVIDER_SPECS: &[(&str, &str)] = &[
    ("google", "Gemini API"),
    ("openai", "OpenAI API"),
    ("anthropic", "Claude API"),
    ("mistral", "Mistral API"),
    ("openrouter", "OpenRouter API"),
    ("minimax", "MiniMax API"),
    ("minimax-token-plan", "MiniMax Token Plan"),
    ("openai-compatible", "OpenAI Compatible"),
    ("fal", "fal.ai (All-in-One)"),
];

/// Feature flags for voice/TTS providers.
/// Active unified provider: `fal.ai` (`CLOUD_TTS_FAL_ENABLED = true`).
/// ElevenLabs, Gemini TTS, HeyGen, Kokoro, and Piper are gated off cleanly while keeping
/// their underlying implementations intact behind 1-line feature switches.
pub const CLOUD_TTS_FAL_ENABLED: bool = true;
pub const CLOUD_TTS_ELEVENLABS_ENABLED: bool = false;
pub const CLOUD_TTS_GEMINI_ENABLED: bool = false;
pub const CLOUD_TTS_HEYGEN_ENABLED: bool = false;
pub const LOCAL_TTS_KOKORO_ENABLED: bool = false;
pub const LOCAL_TTS_PIPER_ENABLED: bool = false;
pub const DEFAULT_TTS_PROVIDER_ID: &str = "fal";
pub const DEFAULT_FAL_VOICE_MODEL_ID: &str = "minimax-2.8-hd";
pub const DEFAULT_FAL_VIDEO_MODEL_ID: &str = "sync-lipsync-v2";
pub const DEFAULT_FAL_VIDEO_RESOLUTION: &str = "720p";
pub const DEFAULT_FAL_LIPSYNC_MODE: &str = "bounce";
pub const DEFAULT_ELEVENLABS_VOICE_ID: &str = "21m00Tcm4TlvDq8ikWAM";
pub const DEFAULT_ELEVENLABS_TTS_MODEL_ID: &str = "eleven_v4_turbo";

/// Curated `fal.ai` voice cloning & speech synthesis models.
pub const FAL_VOICE_MODELS: &[(&str, &str)] = &[
    ("minimax-2.8-hd", "MiniMax Speech 2.8 HD (Studio)"),
    ("chatterbox-multilingual", "Chatterbox Multilingual (Fast)"),
    ("qwen3-tts-1.7b", "Qwen3-TTS 1.7B (Natural)"),
    ("elevenlabs-v4-turbo", "Eleven v4 Turbo (Preset · fal.ai)"),
    ("elevenlabs-v4", "Eleven v4 (Preset · fal.ai)"),
];

/// Pipeline A — Video-to-Video lip-sync models on `fal.ai` for patching an existing webcam
/// recording (preserves real pixels, lighting & background; layout-agnostic for PiP & fullscreen).
pub const FAL_VIDEO_MODELS: &[(&str, &str)] = &[
    ("sync-lipsync-v2", "Sync Lipsync v2 (Default)"),
    ("sync-lipsync-v2-pro", "Sync Lipsync v2 Pro (HD / Fullscreen)"),
    ("sync-lipsync-1.9", "Sync Lipsync 1.9 (Fast / Budget)"),
];

/// Default `fal.ai` Pipeline B (from-scratch talking avatar) model — highest facial/gesture quality.
pub const DEFAULT_FAL_AVATAR_MODEL_ID: &str = "omnihuman-v1.5";
/// Default resolution for `fal.ai` Pipeline B talking avatars — quality-first (`1080p`).
pub const DEFAULT_FAL_AVATAR_RESOLUTION: &str = "1080p";

/// Pipeline B — Image-to-Video talking-avatar models on `fal.ai` for generating a presenter
/// from scratch from a static portrait photo (kept strictly separate from existing-webcam lip-sync).
pub const FAL_PHOTO_AVATAR_MODELS: &[(&str, &str)] = &[
    ("omnihuman-v1.5", "OmniHuman v1.5 (Highest Quality)"),
    ("kling-avatar-v2-pro", "Kling Avatar v2 Pro (HD / Fast)"),
    ("creatify-aurora", "Creatify Aurora (Studio)"),
];

/// Supported output resolutions for `fal.ai` PiP video models.
pub const FAL_VIDEO_RESOLUTIONS: &[&str] = &["480p", "720p", "1080p"];

/// Supported lip-sync timing modes for `fal.ai` Sync Lipsync models.
pub const FAL_LIPSYNC_MODES: &[(&str, &str)] = &[
    ("bounce", "Bounce"),
    ("loop", "Loop"),
    ("cut_off", "Cut off"),
];

/// Default curated Chat AI models routed through `fal.ai`'s OpenRouter endpoint.
pub const FAL_LLM_DEFAULT_MODELS: &[&str] = &[
    "google/gemini-4-hydrogen",
    "google/gemini-4-neon",
    "google/gemini-4-carbon",
    "google/gemini-3.8-flash",
    "anthropic/claude-opus-5.5",
    "anthropic/claude-sonnet-5.5",
    "anthropic/claude-haiku-5.5",
    "openai/gpt-5.6-sol",
    "openai/gpt-5.6-luna",
    "openai/gpt-5.5",
    "deepseek/deepseek-v4.1-flash",
];

/// Verified live ElevenLabs TTS models (`GET /v1/models`), with `eleven_v4_turbo` as default.
pub const ELEVENLABS_TTS_MODELS: &[(&str, &str)] = &[
    ("eleven_v4_turbo", "Eleven v4 Turbo"),
    ("eleven_v4", "Eleven v4"),
    ("eleven_v3", "Eleven v3"),
    ("eleven_multilingual_v2", "Eleven Multilingual v2"),
    ("eleven_flash_v2_5", "Eleven Flash v2.5"),
    ("eleven_turbo_v2_5", "Eleven Turbo v2.5"),
];
/// Sentinel voice ID instructing OpenScreen to transparently auto-clone the speaker's voice
/// from the active recording, cache it, and synthesize the inserted passage in one seamless pass.
pub const AUTO_CLONE_VOICE_ID: &str = "__auto_clone__";

pub fn fal_voice_model_label(model_id: &str) -> &'static str {
    FAL_VOICE_MODELS
        .iter()
        .find(|(id, _)| *id == model_id)
        .map(|(_, lbl)| *lbl)
        .unwrap_or("MiniMax Speech 2.8 HD (Studio)")
}

pub fn fal_video_model_label(model_id: &str) -> &'static str {
    FAL_VIDEO_MODELS
        .iter()
        .chain(FAL_PHOTO_AVATAR_MODELS.iter())
        .find(|(id, _)| *id == model_id)
        .map(|(_, lbl)| *lbl)
        .unwrap_or("Sync Lipsync v2 (Default)")
}

/// Normalize a persisted `fal.ai` Pipeline A (existing-webcam lip-sync) model ID.
/// Photo-avatar models from Pipeline B fall back cleanly to `DEFAULT_FAL_VIDEO_MODEL_ID`.
pub fn fal_normalize_lipsync_video_model(model_id: &str) -> &'static str {
    match model_id.trim() {
        "sync-lipsync-v2-pro" => "sync-lipsync-v2-pro",
        "sync-lipsync-1.9" => "sync-lipsync-1.9",
        _ => DEFAULT_FAL_VIDEO_MODEL_ID,
    }
}

/// Normalize a `fal.ai` Pipeline B (from-scratch photo avatar) model ID.
pub fn fal_normalize_avatar_model(model_id: &str) -> &'static str {
    match model_id.trim() {
        "kling-avatar-v2-pro" => "kling-avatar-v2-pro",
        "creatify-aurora" => "creatify-aurora",
        _ => DEFAULT_FAL_AVATAR_MODEL_ID,
    }
}

pub fn fal_avatar_model_label(model_id: &str) -> &'static str {
    let norm = fal_normalize_avatar_model(model_id);
    FAL_PHOTO_AVATAR_MODELS
        .iter()
        .find(|(id, _)| *id == norm)
        .map(|(_, lbl)| *lbl)
        .unwrap_or("OmniHuman v1.5 (Highest Quality)")
}

pub fn fal_avatar_model_endpoint(model_id: &str) -> &'static str {
    match fal_normalize_avatar_model(model_id) {
        "kling-avatar-v2-pro" => "fal-ai/kling-video/ai-avatar/v2/pro",
        "creatify-aurora" => "fal-ai/creatify/aurora",
        _ => "fal-ai/bytedance/omnihuman/v1.5",
    }
}

/// Target maximum height (pixels) for `fal.ai` webcam lip-sync segment extraction.
pub fn fal_video_resolution_max_height(res: &str) -> u32 {
    match fal_normalize_video_resolution(res) {
        "480p" => 480,
        "1080p" => 1080,
        _ => 720,
    }
}

fn default_fal_voice_model_id() -> String {
    DEFAULT_FAL_VOICE_MODEL_ID.to_string()
}

fn default_fal_video_model_id() -> String {
    DEFAULT_FAL_VIDEO_MODEL_ID.to_string()
}

fn default_fal_video_resolution() -> String {
    DEFAULT_FAL_VIDEO_RESOLUTION.to_string()
}

fn default_fal_lipsync_mode() -> String {
    DEFAULT_FAL_LIPSYNC_MODE.to_string()
}

/// Whether the chosen `fal.ai` voice model requires cloning a speaker sample from the recording
/// (false for preset-voice models such as Eleven v4 Turbo / Eleven v4).
pub fn fal_voice_model_uses_cloning(model_id: &str) -> bool {
    !matches!(model_id.trim(), "elevenlabs-v4-turbo" | "elevenlabs-v4")
}

/// Normalize a user/persisted `fal.ai` PiP video resolution (`480p` | `720p` | `1080p`).
pub fn fal_normalize_video_resolution(res: &str) -> &'static str {
    match res.trim().to_ascii_lowercase().as_str() {
        "480p" => "480p",
        "1080p" => "1080p",
        _ => DEFAULT_FAL_VIDEO_RESOLUTION,
    }
}

/// Normalize a user/persisted `fal.ai` Sync Lipsync timing mode (`bounce` | `loop` | `cut_off`).
pub fn fal_normalize_lipsync_mode(mode: &str) -> &'static str {
    match mode.trim().to_ascii_lowercase().as_str() {
        "loop" => "loop",
        "cut_off" | "cutoff" | "cut off" => "cut_off",
        _ => DEFAULT_FAL_LIPSYNC_MODE,
    }
}

pub fn elevenlabs_model_label(model_id: &str) -> &'static str {
    ELEVENLABS_TTS_MODELS
        .iter()
        .find(|(id, _)| *id == model_id)
        .map(|(_, lbl)| *lbl)
        .unwrap_or("Eleven v4 Turbo")
}

fn default_elevenlabs_model_id() -> String {
    DEFAULT_ELEVENLABS_TTS_MODEL_ID.to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TtsProviderKind {
    Fal,
    ElevenLabs,
    Gemini,
    HeyGen,
    Kokoro,
    Piper,
}

impl TtsProviderKind {
    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "fal" | "fal.ai" | "fal-ai" => Some(Self::Fal),
            "elevenlabs" => Some(Self::ElevenLabs),
            "gemini" => Some(Self::Gemini),
            "heygen" => Some(Self::HeyGen),
            "kokoro" => Some(Self::Kokoro),
            "piper" => Some(Self::Piper),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Fal => "fal",
            Self::ElevenLabs => "elevenlabs",
            Self::Gemini => "gemini",
            Self::HeyGen => "heygen",
            Self::Kokoro => "kokoro",
            Self::Piper => "piper",
        }
    }

    pub fn is_enabled_in_ui(self) -> bool {
        match self {
            Self::Fal => CLOUD_TTS_FAL_ENABLED,
            Self::ElevenLabs => CLOUD_TTS_ELEVENLABS_ENABLED,
            Self::Gemini => CLOUD_TTS_GEMINI_ENABLED,
            Self::HeyGen => CLOUD_TTS_HEYGEN_ENABLED,
            Self::Kokoro => LOCAL_TTS_KOKORO_ENABLED,
            Self::Piper => LOCAL_TTS_PIPER_ENABLED,
        }
    }
}

pub fn is_tts_provider_enabled(provider_id: &str) -> bool {
    TtsProviderKind::from_id(provider_id)
        .map(TtsProviderKind::is_enabled_in_ui)
        .unwrap_or(false)
}

/// Canonical TTS & Avatar specs `(id, display_label, default_voice, is_local)`.
/// Indices stay stable across feature-flag flips; UI surfaces iterate `enabled_tts_provider_specs()`.
pub const TTS_PROVIDER_SPECS: &[(&str, &str, &str, bool)] = &[
    ("gemini", "Gemini TTS", "Kore", false),
    ("elevenlabs", "ElevenLabs", DEFAULT_ELEVENLABS_VOICE_ID, false),
    ("kokoro", "Kokoro (Local)", "af_heart", true),
    ("piper", "Piper (Local)", "fr_FR-upmc-medium", true),
    ("heygen", "HeyGen", "default", false),
    ("fal", "fal.ai", AUTO_CLONE_VOICE_ID, false),
];

pub fn default_tts_provider_index() -> usize {
    TTS_PROVIDER_SPECS
        .iter()
        .position(|(id, _, _, _)| *id == DEFAULT_TTS_PROVIDER_ID)
        .unwrap_or(5)
}

/// Enabled TTS providers as `(canonical_index, id, display_label, default_voice, is_local)`.
pub fn enabled_tts_provider_specs() -> Vec<(usize, &'static str, &'static str, &'static str, bool)> {
    TTS_PROVIDER_SPECS
        .iter()
        .enumerate()
        .filter(|(_, (id, _, _, _))| is_tts_provider_enabled(id))
        .map(|(idx, &(id, label, voice, is_local))| (idx, id, label, voice, is_local))
        .collect()
}

pub const STT_LANGUAGE_CODES: &[&str] = &["auto", "en", "fr", "es", "de", "ja", "ar"];

/// Full scrollable list of caption translation target languages `(code, native_label)`.
pub const TRANSLATION_LANGUAGES: &[(&str, &str)] = &[
    ("en", "English"),
    ("fr", "Français"),
    ("es", "Español"),
    ("de", "Deutsch"),
    ("it", "Italiano"),
    ("pt", "Português"),
    ("nl", "Nederlands"),
    ("pl", "Polski"),
    ("ru", "Русский"),
    ("ar", "العربية"),
    ("hi", "हिन्दी"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("zh", "中文"),
    ("tr", "Türkçe"),
    ("sv", "Svenska"),
    ("id", "Bahasa Indonesia"),
    ("vi", "Tiếng Việt"),
];

/// Whisper model metadata `(display_name, ggml_filename_hint, size_label)`.
pub const WHISPER_MODEL_SPECS: &[(&str, &str, &str)] = &[
    ("Tiny", "ggml-tiny", "75 MB"),
    ("Base", "ggml-base", "142 MB"),
    ("Small", "ggml-small", "264 MB"),
    ("Medium", "ggml-medium", "769 MB"),
];

/// Reasoning effort choices `(wire_id, display_label)` for reasoning-capable LLM providers.
pub const REASONING_EFFORTS: &[(&str, &str)] = &[
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
];

pub fn provider_supports_reasoning(provider_id: &str) -> bool {
    matches!(
        provider_id,
        "openai" | "anthropic" | "google" | "openrouter" | "fal"
    )
}

/// Compare two semver strings such as `"2.5.0"` and `"v2.6.1"`.
pub fn compare_semver(current: &str, latest: &str) -> std::cmp::Ordering {
    let parse = |s: &str| semver::Version::parse(s.trim().trim_start_matches(['v', 'V']));
    match (parse(current), parse(latest)) {
        (Ok(current), Ok(latest)) => current.cmp_precedence(&latest),
        // A non-version tag cannot prove that an update is newer.
        _ => std::cmp::Ordering::Equal,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
}

/// Parse a GitHub Releases API JSON payload into an `UpdateCheckResult`.
pub fn parse_github_release_payload(
    current_version: &str,
    body: &[u8],
) -> anyhow::Result<UpdateCheckResult> {
    let val: serde_json::Value = serde_json::from_slice(body)?;
    let tag = val
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Release feed missing tag_name"))?;
    let url = val
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("https://github.com/getopenscreen/openscreen/releases/latest")
        .to_string();
    let update_available = compare_semver(current_version, tag) == std::cmp::Ordering::Less;
    Ok(UpdateCheckResult {
        current_version: current_version.trim_start_matches(['v', 'V']).to_string(),
        latest_version: tag.trim_start_matches(['v', 'V']).to_string(),
        update_available,
        release_url: url,
    })
}

/// Perform a real HTTPS check against the configured OpenScreen GitHub Releases API endpoint.
pub fn check_latest_github_release(
    current_version: &str,
    url_override: Option<&str>,
) -> anyhow::Result<UpdateCheckResult> {
    let env_url = std::env::var("OPENSCREEN_UPDATE_URL")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let endpoint = url_override
        .or(env_url.as_deref())
        .unwrap_or("https://api.github.com/repos/getopenscreen/openscreen/releases/latest");
    #[cfg(windows)]
    {
        let ua = format!("OpenScreen-Native/{APP_VERSION}");
        let headers = [
            ("Accept", "application/vnd.github+json"),
            ("User-Agent", ua.as_str()),
        ];
        let (status, body) = winhttp_request_bytes(
            "GET",
            endpoint,
            &headers,
            None,
            std::time::Duration::from_secs(10),
        )?;
        if !(200..=299).contains(&status) {
            anyhow::bail!("Update server returned HTTP {status}");
        }
        parse_github_release_payload(current_version, &body)
    }
    #[cfg(not(windows))]
    {
        let ua = format!("OpenScreen-Native/{APP_VERSION}");
        let output = std::process::Command::new("curl")
            .args([
                "-fsSL",
                "--max-time",
                "10",
                "-H",
                "Accept: application/vnd.github+json",
                "-H",
                &format!("User-Agent: {ua}"),
                endpoint,
            ])
            .output()
            .map_err(|e| anyhow::anyhow!("Failed to run curl for update check: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("Update check failed: {}", stderr.trim());
        }
        parse_github_release_payload(current_version, &output.stdout)
    }
}

/// Platform native binary staging directory under `electron/native/bin/<platform_bin_dir>/`.
pub const fn platform_bin_dir() -> &'static str {
    if cfg!(windows) {
        "win32-x64"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "darwin-arm64"
    } else if cfg!(target_os = "macos") {
        "darwin-x64"
    } else if cfg!(target_arch = "aarch64") {
        "linux-arm64"
    } else {
        "linux-x64"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeTtsAudioConfig {
    pub tts_provider: String,
    pub tts_voice: String,
    #[serde(default = "default_elevenlabs_model_id", alias = "modelId")]
    pub elevenlabs_model_id: String,
    #[serde(default = "default_fal_voice_model_id")]
    pub fal_voice_model: String,
    #[serde(default = "default_fal_video_model_id")]
    pub fal_video_model: String,
    #[serde(default = "default_fal_video_resolution")]
    pub fal_video_resolution: String,
    #[serde(default = "default_fal_lipsync_mode")]
    pub fal_lipsync_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fal_minimax_voice_id: Option<String>,
    pub whisper_model: String,
    pub stt_language: String,
    #[serde(default)]
    pub auto_transcribe_import: bool,
    pub voice_enhance_enabled: bool,
    pub mute_recording: bool,
}

impl Default for NativeTtsAudioConfig {
    fn default() -> Self {
        Self {
            tts_provider: DEFAULT_TTS_PROVIDER_ID.to_string(),
            tts_voice: AUTO_CLONE_VOICE_ID.to_string(),
            elevenlabs_model_id: DEFAULT_ELEVENLABS_TTS_MODEL_ID.to_string(),
            fal_voice_model: DEFAULT_FAL_VOICE_MODEL_ID.to_string(),
            fal_video_model: DEFAULT_FAL_VIDEO_MODEL_ID.to_string(),
            fal_video_resolution: DEFAULT_FAL_VIDEO_RESOLUTION.to_string(),
            fal_lipsync_mode: DEFAULT_FAL_LIPSYNC_MODE.to_string(),
            fal_minimax_voice_id: None,
            whisper_model: "Base".to_string(),
            stt_language: "auto".to_string(),
            auto_transcribe_import: false,
            voice_enhance_enabled: true,
            mute_recording: false,
        }
    }
}

/// Unified persisted recording preferences shared between the floating HUD and Record Stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingPrefs {
    #[serde(default)]
    pub system_audio: bool,
    #[serde(default)]
    pub mic_enabled: bool,
    #[serde(default)]
    pub camera_enabled: bool,
    #[serde(default)]
    pub mic_device_id: Option<String>,
    #[serde(default)]
    pub cam_device_id: Option<String>,
    #[serde(default = "default_camera_quality")]
    pub camera_quality: String,
    #[serde(default = "default_true")]
    pub editable_cursor: bool,
    #[serde(default = "default_true")]
    pub auto_zoom: bool,
    #[serde(default)]
    pub hide_desktop_icons: bool,
    /// Live / composited sanitized keystroke overlay opt-in (PR #1633, default false).
    #[serde(default)]
    pub keystroke_overlay_enabled: bool,
    #[serde(default)]
    pub echo_cancellation: bool,
    #[serde(default)]
    pub countdown_sec: u8,
    #[serde(default)]
    pub recordings_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_theme: Option<String>,
}

pub const EDITOR_WINDOW_FILE: &str = "editor-window.json";

/// Persisted Win32 editor window normal bounds & maximized flag (`CHK-4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorWindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

/// Sanitize a persisted or user-supplied camera quality setting (`CHK-2`).
/// Only `1080p`, `1440p`, and `2160p` are valid; anything else falls back to `2160p` (4K).
pub fn sanitize_camera_quality(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1080p" => "1080p".to_string(),
        "1440p" => "1440p".to_string(),
        "2160p" | "4k" => "2160p".to_string(),
        _ => "2160p".to_string(),
    }
}

fn default_camera_quality() -> String {
    "2160p".to_string()
}

/// Load persisted editor window bounds with strict validation (`CHK-4`).
/// Rejects malformed JSON, non-boolean `maximized`, non-positive dimensions, or absurd coordinates.
pub fn load_editor_window_bounds(config_dir: &Path) -> Option<EditorWindowBounds> {
    let raw = fs::read_to_string(config_dir.join(EDITOR_WINDOW_FILE)).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let obj = val.as_object()?;
    let x = obj.get("x")?.as_i64()?;
    let y = obj.get("y")?.as_i64()?;
    let width = obj.get("width")?.as_i64()?;
    let height = obj.get("height")?.as_i64()?;
    let maximized = obj.get("maximized")?.as_bool()?;
    if !(640..=16_384).contains(&width)
        || !(480..=16_384).contains(&height)
        || !(-32_768..=32_768).contains(&x)
        || !(-32_768..=32_768).contains(&y)
    {
        return None;
    }
    Some(EditorWindowBounds {
        x: x as i32,
        y: y as i32,
        width: width as i32,
        height: height as i32,
        maximized,
    })
}

/// Atomically persist editor window bounds to `<config_dir>/editor-window.json` (`CHK-4`).
pub fn save_editor_window_bounds(config_dir: &Path, bounds: &EditorWindowBounds) -> Result<()> {
    if bounds.width <= 0 || bounds.height <= 0 {
        anyhow::bail!("Refusing to persist non-positive editor window dimensions");
    }
    fs::create_dir_all(config_dir)
        .with_context(|| format!("failed to create settings dir {}", config_dir.display()))?;
    let json = serde_json::to_string_pretty(bounds)?;
    openscreen_core::store::write_file_atomic(
        &config_dir.join(EDITOR_WINDOW_FILE),
        json.as_bytes(),
    )?;
    Ok(())
}

fn default_true() -> bool {
    true
}

impl Default for RecordingPrefs {
    fn default() -> Self {
        Self {
            system_audio: false,
            mic_enabled: false,
            camera_enabled: false,
            mic_device_id: None,
            cam_device_id: None,
            camera_quality: default_camera_quality(),
            editable_cursor: true,
            auto_zoom: true,
            hide_desktop_icons: false,
            keystroke_overlay_enabled: false,
            echo_cancellation: false,
            countdown_sec: 0,
            recordings_dir: None,
            ui_locale: None,
            ui_theme: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedNativeSettings {
    pub llm_config: LlmConfig,
    pub mcp_settings: McpSettings,
    pub audio_config: AudioConfig,
    pub tts_audio_config: NativeTtsAudioConfig,
    #[serde(default)]
    pub recordings_dir: Option<String>,
    #[serde(default)]
    pub rec_countdown_sec: u8,
    #[serde(default)]
    pub recording_prefs: RecordingPrefs,
    /// Successful export counter driving v2.5.0 First-Export GitHub Star callout (`EXP-4`).
    #[serde(default)]
    pub successful_exports: u32,
    /// User clicked Star or No thanks on the First-Export GitHub Star callout (`EXP-4`).
    #[serde(default)]
    pub star_prompt_dismissed: bool,
    /// Preferred timeline transport clock readout (`timeline` raw vs `output` exported duration, `#1806`).
    #[serde(default)]
    pub transport_clock: openscreen_core::audio_live::TransportClockMode,
    /// Opt-in "Made with OpenScreen" end credit on export (OFF by default, `#1702`).
    #[serde(default)]
    pub export_credit: bool,
}

/// Pure v2.5.0 First-Export GitHub Star trigger (`electron/star-prompt.ts:11-55`, `EXP-4`):
/// offers the callout ONLY once when `successful_exports == 1`, not dismissed, and not recording.
pub const fn offers_star_prompt(
    successful_exports: u32,
    dismissed: bool,
    recording: bool,
) -> bool {
    !dismissed && !recording && successful_exports == 1
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedRecordingSettings {
    #[serde(default)]
    recordings_dir: Option<String>,
    #[serde(default)]
    rec_countdown_sec: u8,
    #[serde(default)]
    system_audio: bool,
    #[serde(default)]
    mic_enabled: bool,
    #[serde(default)]
    camera_enabled: bool,
    #[serde(default)]
    mic_device_id: Option<String>,
    #[serde(default)]
    cam_device_id: Option<String>,
    #[serde(default)]
    camera_quality: Option<String>,
    #[serde(default)]
    editable_cursor: Option<bool>,
    #[serde(default)]
    auto_zoom: Option<bool>,
    #[serde(default)]
    hide_desktop_icons: bool,
    #[serde(default)]
    keystroke_overlay_enabled: bool,
    #[serde(default)]
    echo_cancellation: bool,
    #[serde(default)]
    successful_exports: u32,
    #[serde(default)]
    star_prompt_dismissed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ui_locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ui_theme: Option<String>,
    #[serde(default)]
    transport_clock: openscreen_core::audio_live::TransportClockMode,
    #[serde(default)]
    export_credit: bool,
}

const RECORDING_CONFIG_FILE: &str = "recording-settings.json";

impl Default for PersistedNativeSettings {
    fn default() -> Self {
        Self {
            llm_config: LlmConfig {
                provider: "google".to_string(),
                model: "gemini-3-flash-preview".to_string(),
                base_url: None,
                reasoning_effort: None,
                allow_agent_edits: Some(true),
            },
            mcp_settings: McpSettings {
                enabled: false,
                allow_edits: false,
                ..McpSettings::default()
            },
            audio_config: AudioConfig::default(),
            tts_audio_config: NativeTtsAudioConfig::default(),
            recordings_dir: None,
            rec_countdown_sec: 0,
            recording_prefs: RecordingPrefs::default(),
            successful_exports: 0,
            star_prompt_dismissed: false,
            transport_clock: openscreen_core::audio_live::TransportClockMode::Timeline,
            export_credit: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttProbeStatus {
    pub server_bin: Option<PathBuf>,
    pub whisper_model_present: bool,
    pub vad_model_present: bool,
    pub ready: bool,
    pub summary: String,
    #[serde(default)]
    pub whisper_model_path: Option<PathBuf>,
    #[serde(default)]
    pub vad_model_path: Option<PathBuf>,
    #[serde(default)]
    pub models_disk_bytes: u64,
}

pub fn normalize_llm_provider_id(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "fal" | "fal.ai" | "fal-ai" => "fal",
        "gemini" | "google" => "google",
        "openai" => "openai",
        "anthropic" | "claude" => "anthropic",
        "mistral" => "mistral",
        "openrouter" => "openrouter",
        "minimax" => "minimax",
        "minimax-token-plan" => "minimax-token-plan",
        "ollama" | "local ollama" | "openai-compatible" | "custom" => "openai-compatible",
        _ => "google",
    }
}

pub use openscreen_core::narration_clips::default_app_config_dir;

pub fn default_electron_user_data_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed)
                    .join("Library")
                    .join("Application Support")
                    .join("Openscreen");
            }
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let trimmed = appdata.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("Openscreen");
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("Openscreen");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(".config").join("Openscreen");
        }
    }
    default_app_config_dir()
}

pub fn tts_secret_account(tts_id: &str) -> String {
    if tts_id.eq_ignore_ascii_case("fal") {
        openscreen_core::secrets::llm_secret_account("fal")
    } else {
        format!("openscreen.tts.{tts_id}")
    }
}

pub fn resolve_tts_api_key(
    vault: &dyn SecretStore,
    tts_id: &str,
) -> Result<(Option<SecretString>, CredentialSource)> {
    let env_keys: &[&str] = match tts_id {
        "fal" => &["FAL_KEY", "FAL_API_KEY"],
        "elevenlabs" => &["ELEVENLABS_API_KEY"],
        "heygen" => &["HEYGEN_API_KEY"],
        "gemini" => &[
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "GOOGLE_GENERATIVE_AI_API_KEY",
        ],
        _ => &[],
    };
    for key in env_keys {
        if let Ok(val) = std::env::var(key) {
            if !val.trim().is_empty() {
                return Ok((Some(SecretString::new(val)), CredentialSource::EnvVar));
            }
        }
    }
    if let Some(secret) = vault.get_secret(&tts_secret_account(tts_id))? {
        if !secret.is_empty() {
            return Ok((Some(secret), CredentialSource::Vault));
        }
    }
    if tts_id == "fal" {
        if let Some(secret) = vault.get_secret("openscreen.tts.fal")? {
            if !secret.is_empty() {
                return Ok((Some(secret), CredentialSource::Vault));
            }
        }
    }
    if tts_id == "gemini" {
        if let Ok((Some(secret), src)) = resolve_provider_api_key(vault, "google", &[]) {
            return Ok((Some(secret), src));
        }
    }
    Ok((None, CredentialSource::None))
}

pub fn format_credential_status(secret: &Option<SecretString>, src: CredentialSource) -> String {
    match (secret, src) {
        (Some(sec), CredentialSource::EnvVar) => format!("Env ({})", sec.masked_preview()),
        (Some(sec), CredentialSource::Vault) => format!("Vault ({})", sec.masked_preview()),
        _ => "Not set".to_string(),
    }
}

pub fn load_persisted_settings(config_dir: &Path) -> PersistedNativeSettings {
    let mut out = PersistedNativeSettings::default();
    if let Ok(raw) = fs::read_to_string(config_dir.join(LLM_CONFIG_FILE)) {
        if let Ok(mut parsed) = serde_json::from_str::<LlmConfig>(&raw) {
            parsed.provider = normalize_llm_provider_id(&parsed.provider).to_string();
            out.llm_config = parsed;
        }
    }
    if let Ok(raw) = fs::read_to_string(config_dir.join(MCP_SETTINGS_FILE)) {
        if let Ok(parsed) = serde_json::from_str::<McpSettings>(&raw) {
            out.mcp_settings = parsed;
        }
    }
    if let Ok(raw) = fs::read_to_string(config_dir.join(AUDIO_CONFIG_FILE)) {
        if let Ok(parsed) = serde_json::from_str::<AudioConfig>(&raw) {
            out.audio_config = parsed;
        }
    }
    if let Ok(raw) = fs::read_to_string(config_dir.join(TTS_CONFIG_FILE)) {
        if let Ok(parsed) = serde_json::from_str::<NativeTtsAudioConfig>(&raw) {
            out.tts_audio_config = parsed;
        }
    }
    if let Ok(raw) = fs::read_to_string(config_dir.join(RECORDING_CONFIG_FILE)) {
        if let Ok(parsed) = serde_json::from_str::<PersistedRecordingSettings>(&raw) {
            out.recordings_dir = parsed.recordings_dir.clone();
            out.rec_countdown_sec = parsed.rec_countdown_sec;
            out.recording_prefs = RecordingPrefs {
                system_audio: parsed.system_audio,
                mic_enabled: parsed.mic_enabled,
                camera_enabled: parsed.camera_enabled,
                mic_device_id: parsed.mic_device_id,
                cam_device_id: parsed.cam_device_id,
                camera_quality: parsed
                    .camera_quality
                    .as_deref()
                    .map(sanitize_camera_quality)
                    .unwrap_or_else(default_camera_quality),
                editable_cursor: parsed.editable_cursor.unwrap_or(true),
                auto_zoom: parsed.auto_zoom.unwrap_or(true),
                hide_desktop_icons: parsed.hide_desktop_icons,
                keystroke_overlay_enabled: parsed.keystroke_overlay_enabled,
                echo_cancellation: parsed.echo_cancellation,
                countdown_sec: parsed.rec_countdown_sec,
                recordings_dir: parsed.recordings_dir,
                ui_locale: parsed.ui_locale,
                ui_theme: parsed.ui_theme,
            };
            out.successful_exports = parsed.successful_exports;
            out.star_prompt_dismissed = parsed.star_prompt_dismissed;
            out.transport_clock = parsed.transport_clock;
            out.export_credit = parsed.export_credit;
        }
    }
    if out.recordings_dir.is_none() {
        if let Ok(raw) = fs::read_to_string(config_dir.join(RECORDINGS_LOCATION_FILE)) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                let loc = val
                    .get("recordingsDir")
                    .or_else(|| val.get("recordings_dir"))
                    .or_else(|| val.get("path"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                if let Some(dir) = loc {
                    out.recordings_dir = Some(dir.clone());
                    out.recording_prefs.recordings_dir = Some(dir);
                }
            }
        }
    }
    out
}

pub fn save_persisted_settings(
    config_dir: &Path,
    settings: &PersistedNativeSettings,
) -> Result<()> {
    fs::create_dir_all(config_dir)
        .with_context(|| format!("failed to create settings dir {}", config_dir.display()))?;
    fs::write(
        config_dir.join(LLM_CONFIG_FILE),
        serde_json::to_string_pretty(&settings.llm_config)?,
    )?;
    fs::write(
        config_dir.join(MCP_SETTINGS_FILE),
        serde_json::to_string_pretty(&settings.mcp_settings)?,
    )?;
    fs::write(
        config_dir.join(AUDIO_CONFIG_FILE),
        serde_json::to_string_pretty(&settings.audio_config)?,
    )?;
    fs::write(
        config_dir.join(TTS_CONFIG_FILE),
        serde_json::to_string_pretty(&settings.tts_audio_config)?,
    )?;
    let rec_dir = settings
        .recordings_dir
        .clone()
        .or_else(|| settings.recording_prefs.recordings_dir.clone());
    let countdown = if settings.rec_countdown_sec > 0 {
        settings.rec_countdown_sec
    } else {
        settings.recording_prefs.countdown_sec
    };
    fs::write(
        config_dir.join(RECORDING_CONFIG_FILE),
        serde_json::to_string_pretty(&PersistedRecordingSettings {
            recordings_dir: rec_dir.clone(),
            rec_countdown_sec: countdown,
            system_audio: settings.recording_prefs.system_audio,
            mic_enabled: settings.recording_prefs.mic_enabled,
            camera_enabled: settings.recording_prefs.camera_enabled,
            mic_device_id: settings.recording_prefs.mic_device_id.clone(),
            cam_device_id: settings.recording_prefs.cam_device_id.clone(),
            camera_quality: Some(sanitize_camera_quality(&settings.recording_prefs.camera_quality)),
            editable_cursor: Some(settings.recording_prefs.editable_cursor),
            auto_zoom: Some(settings.recording_prefs.auto_zoom),
            hide_desktop_icons: settings.recording_prefs.hide_desktop_icons,
            keystroke_overlay_enabled: settings.recording_prefs.keystroke_overlay_enabled,
            echo_cancellation: settings.recording_prefs.echo_cancellation,
            successful_exports: settings.successful_exports,
            star_prompt_dismissed: settings.star_prompt_dismissed,
            ui_locale: settings.recording_prefs.ui_locale.clone(),
            ui_theme: settings.recording_prefs.ui_theme.clone(),
            transport_clock: settings.transport_clock,
            export_credit: settings.export_credit,
        })?,
    )?;
    let loc_path = config_dir.join(RECORDINGS_LOCATION_FILE);
    if let Some(ref custom_dir) = rec_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        fs::write(
            &loc_path,
            serde_json::to_string_pretty(&serde_json::json!({
                "recordingsDir": custom_dir
            }))?,
        )?;
    } else if loc_path.is_file() {
        let _ = fs::remove_file(&loc_path);
    }
    Ok(())
}

/// SSOT global recording hotkey configuration facade in `settings_store` (PR #1809).
///
/// Persists through the canonical `ShortcutMap` (`shortcuts.json`) so Settings -> Hotkeys
/// and the Keyboard Shortcuts modal share one single source of truth with conflict detection
/// and Reset to Defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalRecordingHotkeys {
    pub start_recording: crate::shortcuts_store::ShortcutBinding,
    pub pause_resume_recording: crate::shortcuts_store::ShortcutBinding,
    pub stop_recording: crate::shortcuts_store::ShortcutBinding,
    pub add_marker: crate::shortcuts_store::ShortcutBinding,
    pub toggle_hud: crate::shortcuts_store::ShortcutBinding,
}

impl Default for GlobalRecordingHotkeys {
    fn default() -> Self {
        Self::from_shortcut_map(&crate::shortcuts_store::ShortcutMap::default_bindings())
    }
}

impl GlobalRecordingHotkeys {
    pub fn from_shortcut_map(map: &crate::shortcuts_store::ShortcutMap) -> Self {
        use crate::shortcuts_store::ShortcutActionId;
        Self {
            start_recording: map.binding_for(ShortcutActionId::StartRecording),
            pause_resume_recording: map.binding_for(ShortcutActionId::PauseResumeRecording),
            stop_recording: map.binding_for(ShortcutActionId::StopRecording),
            add_marker: map.binding_for(ShortcutActionId::AddMarker),
            toggle_hud: map.binding_for(ShortcutActionId::ToggleRecording),
        }
    }

    pub fn apply_to_shortcut_map(
        &self,
        map: &mut crate::shortcuts_store::ShortcutMap,
    ) -> std::result::Result<(), crate::shortcuts_store::ShortcutRebindError> {
        use crate::shortcuts_store::ShortcutActionId;
        for (action, binding) in [
            (ShortcutActionId::StartRecording, self.start_recording),
            (
                ShortcutActionId::PauseResumeRecording,
                self.pause_resume_recording,
            ),
            (ShortcutActionId::StopRecording, self.stop_recording),
            (ShortcutActionId::AddMarker, self.add_marker),
            (ShortcutActionId::ToggleRecording, self.toggle_hud),
        ] {
            map.rebind_validated(action, binding)?;
        }
        Ok(())
    }
}

pub fn load_global_recording_hotkeys(config_dir: &Path) -> GlobalRecordingHotkeys {
    let map = crate::shortcuts_store::ShortcutMap::load(config_dir);
    GlobalRecordingHotkeys::from_shortcut_map(&map)
}

pub fn save_global_recording_hotkeys(
    config_dir: &Path,
    hotkeys: &GlobalRecordingHotkeys,
) -> Result<()> {
    let mut map = crate::shortcuts_store::ShortcutMap::load(config_dir);
    hotkeys
        .apply_to_shortcut_map(&mut map)
        .map_err(|err| anyhow::anyhow!("invalid global recording hotkey: {err:?}"))?;
    map.save(config_dir)
}

pub fn reset_global_recording_hotkeys(config_dir: &Path) -> Result<GlobalRecordingHotkeys> {
    let mut map = crate::shortcuts_store::ShortcutMap::load(config_dir);
    map.reset_global_defaults();
    map.save(config_dir)?;
    Ok(GlobalRecordingHotkeys::from_shortcut_map(&map))
}

pub fn find_binary_candidate(names: &[&str]) -> Option<PathBuf> {
    let wants_whisper = names
        .iter()
        .any(|n| n.starts_with("whisper-stt-server"));
    if wants_whisper {
        if let Ok(env_p) = std::env::var("OPENSCREEN_WHISPER_SERVER_EXE") {
            let p = PathBuf::from(env_p.trim());
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let mut dirs = Vec::new();
    let plat_dir = platform_bin_dir();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.to_path_buf());
            dirs.push(dir.join("native"));
            dirs.push(dir.join("../Resources"));
            dirs.push(dir.join("../Resources/native"));
            let mut anc = Some(dir);
            for _ in 0..5 {
                if let Some(a) = anc {
                    dirs.push(a.join("electron/native/bin").join(plat_dir));
                    anc = a.parent();
                } else {
                    break;
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let mut anc = Some(cwd.as_path());
        for _ in 0..4 {
            if let Some(a) = anc {
                dirs.push(a.to_path_buf());
                dirs.push(a.join("electron/native/bin").join(plat_dir));
                anc = a.parent();
            } else {
                break;
            }
        }
    }
    #[cfg(windows)]
    {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let trimmed = local_app.trim();
            if !trimmed.is_empty() {
                dirs.push(
                    PathBuf::from(trimmed)
                        .join("Programs")
                        .join("Openscreen")
                        .join("resources")
                        .join("electron")
                        .join("native")
                        .join("bin")
                        .join(plat_dir),
                );
            }
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        dirs.extend(std::env::split_paths(&path_var));
    }
    for dir in dirs {
        for name in names {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Canonical v2.5.0 STT models root directory (`%APPDATA%\OpenScreen\stt-models`, `STT-3`).
pub fn default_stt_models_dir(config_dir: &Path) -> PathBuf {
    // Allow callers passing either `config_dir` (`%APPDATA%\OpenScreen`) or already `.../stt-models`.
    if config_dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("stt-models"))
    {
        config_dir.to_path_buf()
    } else {
        config_dir.join("stt-models")
    }
}

/// Find an installed Whisper `.bin` model across canonical `stt-models/whisper-ggml/`,
/// `stt-models/`, and legacy `models/` (`STT-3`).
pub fn resolve_installed_whisper_model(
    config_or_models_dir: &Path,
    preferred_filename_hint: Option<&str>,
) -> Option<PathBuf> {
    let stt_root = default_stt_models_dir(config_or_models_dir);
    let mut search_dirs = vec![
        stt_root.join(WHISPER_MODEL.cache_dir),
        stt_root.clone(),
        config_or_models_dir.join("models"),
        config_or_models_dir.to_path_buf(),
    ];
    if let Some(parent) = config_or_models_dir.parent() {
        search_dirs.push(parent.join("stt-models").join(WHISPER_MODEL.cache_dir));
        search_dirs.push(parent.join("stt-models"));
    }
    if let Some(hint) = preferred_filename_hint
        .map(str::trim)
        .filter(|h| !h.is_empty())
    {
        let direct = Path::new(hint);
        if direct.is_file() {
            return Some(direct.to_path_buf());
        }
        for dir in &search_dirs {
            let cand = dir.join(hint);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    for dir in &search_dirs {
        let canonical_cand = dir.join(WHISPER_MODEL.file);
        if canonical_cand.is_file() {
            return Some(canonical_cand);
        }
    }
    let mut small_candidates = Vec::new();
    let mut other_candidates = Vec::new();
    for dir in &search_dirs {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                        let low = name.to_ascii_lowercase();
                        if low.starts_with("ggml-")
                            && low.ends_with(".bin")
                            && !low.contains("silero")
                        {
                            if crate::local_stt::is_dtw_safe_whisper_model_name(&low) {
                                small_candidates.push(p);
                            } else {
                                other_candidates.push(p);
                            }
                        }
                    }
                }
            }
        }
    }
    small_candidates.sort();
    if let Some(best_small) = small_candidates.into_iter().next() {
        return Some(best_small);
    }
    other_candidates.sort();
    other_candidates.into_iter().next()
}

/// Find installed Silero VAD `.bin` model across canonical `stt-models/whisper-ggml/`,
/// `stt-models/`, and legacy `models/` (`STT-3`).
pub fn resolve_installed_vad_model(config_or_models_dir: &Path) -> Option<PathBuf> {
    let stt_root = default_stt_models_dir(config_or_models_dir);
    let canonical = resolve_model_paths(&stt_root);
    if canonical.vad_path.is_file() {
        return Some(canonical.vad_path);
    }
    let mut search_dirs = vec![
        stt_root.join(SILERO_VAD_MODEL.cache_dir),
        stt_root.clone(),
        stt_root.join("whisper-ggml"),
        stt_root.join("silero-vad"),
        config_or_models_dir.join("models"),
        config_or_models_dir.to_path_buf(),
    ];
    if let Some(parent) = config_or_models_dir.parent() {
        search_dirs.push(parent.join("stt-models").join(SILERO_VAD_MODEL.cache_dir));
        search_dirs.push(parent.join("stt-models"));
    }
    for dir in search_dirs {
        let cand = dir.join(SILERO_VAD_MODEL.file);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

pub fn probe_stt_runtime(config_or_models_dir: &Path) -> SttProbeStatus {
    let server_bin = find_binary_candidate(&["whisper-stt-server.exe", "whisper-stt-server"]);
    let stt_root = default_stt_models_dir(config_or_models_dir);
    let canonical = resolve_model_paths(&stt_root);
    let whisper_model_path =
        crate::local_stt::discover_local_whisper_model(config_or_models_dir, None);
    let vad_model_path = resolve_installed_vad_model(config_or_models_dir);
    let whisper_model_present = whisper_model_path.is_some();
    let vad_model_present = vad_model_path.is_some();
    let mut models_disk_bytes = 0u64;
    if let Some(p) = &whisper_model_path {
        models_disk_bytes += fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    }
    if let Some(p) = &vad_model_path {
        models_disk_bytes += fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    }
    let ready = server_bin.is_some() && whisper_model_present;
    let summary = if ready {
        let model_name = whisper_model_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("ggml");
        format!(
            "Ready ({}, {model_name})",
            server_bin
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("whisper-stt-server")
        )
    } else if server_bin.is_none() {
        "Missing whisper-stt-server executable".to_string()
    } else {
        format!(
            "Model not downloaded ({})",
            canonical.whisper_path.file_name().and_then(|n| n.to_str()).unwrap_or("ggml-small-q8_0.bin")
        )
    };
    SttProbeStatus {
        server_bin,
        whisper_model_present,
        vad_model_present,
        ready,
        summary,
        whisper_model_path,
        vad_model_path,
        models_disk_bytes,
    }
}

/// Delete downloaded Whisper & Silero VAD models cleanly (`STT-5`).
pub fn delete_stt_models(config_dir: &Path) -> Result<u64> {
    let stt_root = default_stt_models_dir(config_dir);
    let mut freed = 0u64;
    for spec in STT_MODELS {
        let p = stt_root.join(spec.cache_dir).join(spec.file);
        if p.is_file() {
            freed += fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let _ = fs::remove_file(&p);
        }
        let part = p.with_extension("bin.partial");
        if part.is_file() {
            let _ = fs::remove_file(&part);
        }
    }
    Ok(freed)
}

/// Ensure the canonical Whisper & Silero VAD models exist on disk, streaming from HuggingFace
/// with live byte/percent progress, cancellation, SHA-256 verification, and atomic rename (`STT-5`).
pub fn ensure_stt_models_with_progress(
    config_dir: &Path,
    cancel: &std::sync::atomic::AtomicBool,
    mut on_progress: impl FnMut(&str, u64, u64),
) -> Result<(PathBuf, Option<PathBuf>)> {
    let stt_root = default_stt_models_dir(config_dir);
    if let Some(existing_whisper) = crate::local_stt::discover_local_whisper_model(config_dir, None) {
        let existing_vad = resolve_installed_vad_model(config_dir);
        if existing_vad.is_some() {
            return Ok((existing_whisper, existing_vad));
        }
        // Only Silero VAD is missing (885 KB) — fetch it if not cancelled.
        let vad_dest = stt_root
            .join(SILERO_VAD_MODEL.cache_dir)
            .join(SILERO_VAD_MODEL.file);
        if download_stt_model_spec(&SILERO_VAD_MODEL, &vad_dest, cancel, &mut on_progress).is_ok() {
            return Ok((existing_whisper, Some(vad_dest)));
        }
        return Ok((existing_whisper, None));
    }

    let whisper_dest = stt_root
        .join(WHISPER_MODEL.cache_dir)
        .join(WHISPER_MODEL.file);
    download_stt_model_spec(&WHISPER_MODEL, &whisper_dest, cancel, &mut on_progress)?;

    let vad_dest = stt_root
        .join(SILERO_VAD_MODEL.cache_dir)
        .join(SILERO_VAD_MODEL.file);
    let vad_opt = if vad_dest.is_file()
        || download_stt_model_spec(&SILERO_VAD_MODEL, &vad_dest, cancel, &mut on_progress).is_ok()
    {
        Some(vad_dest)
    } else {
        None
    };
    Ok((whisper_dest, vad_opt))
}

/// Download a specific Whisper model from `WHISPER_MODEL_SPECS` by catalog index (`F9-3`).
pub fn download_whisper_model_by_index(
    config_dir: &Path,
    idx: usize,
    cancel: &std::sync::atomic::AtomicBool,
    mut on_progress: impl FnMut(&str, u64, u64),
) -> Result<PathBuf> {
    let spec = match idx % WHISPER_MODEL_SPECS.len() {
        0 => SttModelSpec {
            id: "whisper-tiny",
            cache_dir: "whisper-ggml",
            file: "ggml-tiny.bin",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin",
            expected_sha256: "",
            approximate_bytes: 77_700_000,
        },
        1 => SttModelSpec {
            id: "whisper-base",
            cache_dir: "whisper-ggml",
            file: "ggml-base.bin",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin",
            expected_sha256: "",
            approximate_bytes: 147_900_000,
        },
        2 => WHISPER_MODEL,
        _ => SttModelSpec {
            id: "whisper-medium",
            cache_dir: "whisper-ggml",
            file: "ggml-medium.bin",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium.bin",
            expected_sha256: "",
            approximate_bytes: 769_000_000,
        },
    };
    let stt_root = default_stt_models_dir(config_dir);
    let dest = stt_root.join(spec.cache_dir).join(spec.file);
    download_stt_model_spec(&spec, &dest, cancel, &mut on_progress)?;
    let vad_dest = stt_root
        .join(SILERO_VAD_MODEL.cache_dir)
        .join(SILERO_VAD_MODEL.file);
    if !vad_dest.is_file() {
        let _ = download_stt_model_spec(&SILERO_VAD_MODEL, &vad_dest, cancel, &mut on_progress);
    }
    Ok(dest)
}

/// Delete a specific installed Whisper model matching `WHISPER_MODEL_SPECS[idx]` (`F9-3`).
pub fn delete_whisper_model_by_index(config_dir: &Path, idx: usize) -> Result<u64> {
    let (_, hint, _) = WHISPER_MODEL_SPECS[idx % WHISPER_MODEL_SPECS.len()];
    let stt_root = default_stt_models_dir(config_dir);
    let mut freed = 0u64;
    let dirs = [
        stt_root.join(WHISPER_MODEL.cache_dir),
        stt_root.clone(),
        config_dir.join("models"),
    ];
    for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let low = name.to_ascii_lowercase();
            if low.starts_with(hint) && (low.ends_with(".bin") || low.ends_with(".bin.partial")) {
                if let Ok(meta) = fs::metadata(&path) {
                    freed = freed.saturating_add(meta.len());
                }
                let _ = fs::remove_file(&path);
            }
        }
    }
    Ok(freed)
}

pub(crate) fn download_stt_model_spec(
    spec: &SttModelSpec,
    dest: &Path,
    cancel: &std::sync::atomic::AtomicBool,
    on_progress: &mut dyn FnMut(&str, u64, u64),
) -> Result<()> {
    if dest.is_file() {
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let part = dest.with_extension("bin.partial");
    let _ = fs::remove_file(&part);
    let res = download_url_to_file_streaming(
        spec.url,
        &part,
        spec.approximate_bytes,
        cancel,
        |done, total| on_progress(spec.id, done, total),
    );
    if let Err(err) = res {
        let _ = fs::remove_file(&part);
        return Err(err);
    }
    if !spec.expected_sha256.is_empty() && !verify_sha256_file(&part, spec.expected_sha256)? {
        let _ = fs::remove_file(&part);
        anyhow::bail!("SHA-256 verification failed for {}", spec.file);
    }
    fs::rename(&part, dest).with_context(|| {
        format!(
            "failed to finalize downloaded model {} -> {}",
            part.display(),
            dest.display()
        )
    })?;
    Ok(())
}

#[cfg(windows)]
fn download_url_to_file_streaming(
    url_str: &str,
    dest_file: &Path,
    expected_bytes: u64,
    cancel: &std::sync::atomic::AtomicBool,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<()> {
    use anyhow::bail;
    use openscreen_core::ai_http::parse_http_url;
    use std::ffi::c_void;
    use std::io::Write;
    use std::ptr;
    use std::sync::atomic::Ordering;

    let url = parse_http_url(url_str)?;
    type HInternet = *mut c_void;
    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_QUERY_CONTENT_LENGTH: u32 = 5;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            psz_agent_w: *const u16,
            dw_access_type: u32,
            psz_proxy_w: *const u16,
            psz_proxy_bypass_w: *const u16,
            dw_flags: u32,
        ) -> HInternet;
        fn WinHttpSetTimeouts(
            h_internet: HInternet,
            n_resolve_timeout: i32,
            n_connect_timeout: i32,
            n_send_timeout: i32,
            n_receive_timeout: i32,
        ) -> i32;
        fn WinHttpConnect(
            h_session: HInternet,
            pswz_server_name: *const u16,
            n_server_port: u16,
            dw_reserved: u32,
        ) -> HInternet;
        fn WinHttpOpenRequest(
            h_connect: HInternet,
            pwsz_verb: *const u16,
            pwsz_object_name: *const u16,
            pwsz_version: *const u16,
            pwsz_referrer: *const u16,
            ppwsz_accept_types: *const *const u16,
            dw_flags: u32,
        ) -> HInternet;
        fn WinHttpSendRequest(
            h_request: HInternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            lp_optional: *const c_void,
            dw_optional_length: u32,
            dw_total_length: u32,
            dw_context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(h_request: HInternet, lp_reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            h_request: HInternet,
            dw_info_level: u32,
            pwsz_name: *const u16,
            lp_buffer: *mut c_void,
            lpdw_buffer_length: *mut u32,
            lpdw_index: *mut u32,
        ) -> i32;
        fn WinHttpReadData(
            h_request: HInternet,
            lp_buffer: *mut c_void,
            dw_number_of_bytes_to_read: u32,
            lpdw_number_of_bytes_read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(h_internet: HInternet) -> i32;
    }

    struct HandleGuard(HInternet);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    let ua = to_wide(&format!("OpenScreen-Native/{APP_VERSION}"));
    let session = HandleGuard(unsafe {
        WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        )
    });
    if session.0.is_null() {
        bail!("WinHttpOpen failed: {}", std::io::Error::last_os_error());
    }
    // 30s stall timeout matching v2.5.0 `modelManager.ts`
    unsafe {
        WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 30_000);
    }
    let host_w = to_wide(&url.host);
    let conn = HandleGuard(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), url.port, 0) });
    if conn.0.is_null() {
        bail!("WinHttpConnect failed: {}", std::io::Error::last_os_error());
    }
    let verb_w = to_wide("GET");
    let path_w = to_wide(&url.path);
    let flags = if url.tls { WINHTTP_FLAG_SECURE } else { 0 };
    let req = HandleGuard(unsafe {
        WinHttpOpenRequest(
            conn.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        )
    });
    if req.0.is_null() {
        bail!(
            "WinHttpOpenRequest failed: {}",
            std::io::Error::last_os_error()
        );
    }
    unsafe {
        if WinHttpSendRequest(req.0, ptr::null(), 0, ptr::null(), 0, 0, 0) == 0 {
            bail!(
                "WinHttpSendRequest failed: {}",
                std::io::Error::last_os_error()
            );
        }
        if WinHttpReceiveResponse(req.0, ptr::null_mut()) == 0 {
            bail!(
                "WinHttpReceiveResponse failed: {}",
                std::io::Error::last_os_error()
            );
        }
    }
    let mut status_code: u32 = 0;
    let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status_code as *mut u32).cast(),
            &mut status_len,
            ptr::null_mut(),
        );
    }
    if !(200..=299).contains(&status_code) {
        bail!("Model download HTTP {status_code} from {url_str}");
    }
    let mut content_len_buf = [0u16; 32];
    let mut content_len_bytes = (content_len_buf.len() * 2) as u32;
    let total_bytes = if unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_CONTENT_LENGTH,
            ptr::null(),
            content_len_buf.as_mut_ptr().cast(),
            &mut content_len_bytes,
            ptr::null_mut(),
        )
    } != 0
    {
        let chars = (content_len_bytes as usize / 2).min(content_len_buf.len());
        String::from_utf16_lossy(&content_len_buf[..chars])
            .trim()
            .parse::<u64>()
            .unwrap_or(expected_bytes)
    } else {
        expected_bytes
    }
    .max(1);

    let mut file = std::fs::File::create(dest_file)?;
    let mut buf = vec![0u8; 65_536];
    let mut downloaded: u64 = 0;
    on_progress(0, total_bytes);
    loop {
        if cancel.load(Ordering::Relaxed) {
            bail!("Model download cancelled");
        }
        let mut read_len: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read_len,
            )
        };
        if ok == 0 {
            bail!(
                "WinHttpReadData failed: {}",
                std::io::Error::last_os_error()
            );
        }
        if read_len == 0 {
            break;
        }
        file.write_all(&buf[..read_len as usize])?;
        downloaded += read_len as u64;
        on_progress(downloaded, total_bytes.max(downloaded));
    }
    file.flush()?;
    Ok(())
}

#[cfg(not(windows))]
fn download_url_to_file_streaming(
    url_str: &str,
    dest_file: &Path,
    expected_bytes: u64,
    cancel: &std::sync::atomic::AtomicBool,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<()> {
    use anyhow::bail;
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering;
    on_progress(0, expected_bytes.max(1));
    let mut child = Command::new("curl")
        .args(["-fSL", "--connect-timeout", "15", "-o"])
        .arg(dest_file)
        .arg(url_str)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to launch curl for model download")?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Model download cancelled");
        }
        if let Ok(meta) = fs::metadata(dest_file) {
            on_progress(meta.len(), expected_bytes.max(meta.len()).max(1));
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                bail!("curl model download failed with {status}");
            }
            let sz = fs::metadata(dest_file).map(|m| m.len()).unwrap_or(expected_bytes);
            on_progress(sz, sz.max(1));
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
}

pub fn probe_local_tts_runtime(tts_id: &str) -> (bool, String) {
    match tts_id {
        "piper" => {
            if let Some(bin) = find_binary_candidate(&["piper.exe", "piper"]) {
                (true, format!("Local Piper OK ({})", bin.display()))
            } else {
                (false, "Missing `piper` binary in PATH or app dir".to_string())
            }
        }
        "kokoro" => {
            if let Some(bin) = find_binary_candidate(&[
                "kokoro-tts.exe",
                "kokoro.exe",
                "kokoro-tts",
                "kokoro",
            ]) {
                (true, format!("Local Kokoro OK ({})", bin.display()))
            } else {
                (
                    false,
                    "Missing `kokoro-tts` / `kokoro` binary in PATH or app dir".to_string(),
                )
            }
        }
        _ => (false, format!("Cloud provider `{tts_id}`")),
    }
}

/// Real TTS / HeyGen synthesis output persisted under `<config_dir>/tts_cache/`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsSynthesisResult {
    pub file_path: PathBuf,
    pub duration_sec: f64,
    pub summary: String,
}

#[cfg(windows)]
pub fn winhttp_request_bytes(
    method: &str,
    url_str: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: std::time::Duration,
) -> Result<(u16, Vec<u8>)> {
    use anyhow::bail;
    use openscreen_core::ai_http::parse_http_url;
    use std::ffi::c_void;
    use std::ptr;

    let url = parse_http_url(url_str)?;
    if !url.tls {
        use std::io::{Read, Write};
        use std::net::TcpStream;
        let addr = format!("{}:{}", url.host, url.port);
        let mut stream = TcpStream::connect(&addr)
            .with_context(|| format!("failed to connect to {addr}"))?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        let payload = body.unwrap_or(&[]);
        let mut req = format!(
            "{method} {} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n",
            url.path,
            payload.len()
        );
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        stream.write_all(req.as_bytes())?;
        if !payload.is_empty() {
            stream.write_all(payload)?;
        }
        stream.flush()?;
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw)?;
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or_else(|| anyhow::anyhow!("malformed HTTP response from {addr}"))?;
        let head = String::from_utf8_lossy(&raw[..split]);
        let status: u16 = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        return Ok((status, raw[split + 4..].to_vec()));
    }

    type HInternet = *mut c_void;
    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            psz_agent_w: *const u16,
            dw_access_type: u32,
            psz_proxy_w: *const u16,
            psz_proxy_bypass_w: *const u16,
            dw_flags: u32,
        ) -> HInternet;
        fn WinHttpSetTimeouts(
            h_internet: HInternet,
            n_resolve_timeout: i32,
            n_connect_timeout: i32,
            n_send_timeout: i32,
            n_receive_timeout: i32,
        ) -> i32;
        fn WinHttpConnect(
            h_session: HInternet,
            pswz_server_name: *const u16,
            n_server_port: u16,
            dw_reserved: u32,
        ) -> HInternet;
        fn WinHttpOpenRequest(
            h_connect: HInternet,
            pwsz_verb: *const u16,
            pwsz_object_name: *const u16,
            pwsz_version: *const u16,
            pwsz_referrer: *const u16,
            ppwsz_accept_types: *const *const u16,
            dw_flags: u32,
        ) -> HInternet;
        fn WinHttpAddRequestHeaders(
            h_request: HInternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            dw_modifiers: u32,
        ) -> i32;
        fn WinHttpSendRequest(
            h_request: HInternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            lp_optional: *const c_void,
            dw_optional_length: u32,
            dw_total_length: u32,
            dw_context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(h_request: HInternet, lp_reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            h_request: HInternet,
            dw_info_level: u32,
            pwsz_name: *const u16,
            lp_buffer: *mut c_void,
            lpdw_buffer_length: *mut u32,
            lpdw_index: *mut u32,
        ) -> i32;
        fn WinHttpReadData(
            h_request: HInternet,
            lp_buffer: *mut c_void,
            dw_number_of_bytes_to_read: u32,
            lpdw_number_of_bytes_read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(h_internet: HInternet) -> i32;
    }

    struct HandleGuard(HInternet);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    let ua = to_wide("OpenScreen-Native/0.3");
    let session = HandleGuard(unsafe {
        WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        )
    });
    if session.0.is_null() {
        bail!("WinHttpOpen failed: {}", std::io::Error::last_os_error());
    }
    let ms = timeout.as_millis().min(180_000) as i32;
    unsafe {
        WinHttpSetTimeouts(session.0, ms, ms, ms, ms);
    }
    let host_w = to_wide(&url.host);
    let conn = HandleGuard(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), url.port, 0) });
    if conn.0.is_null() {
        bail!("WinHttpConnect failed: {}", std::io::Error::last_os_error());
    }
    let verb_w = to_wide(method);
    let path_w = to_wide(&url.path);
    let req = HandleGuard(unsafe {
        WinHttpOpenRequest(
            conn.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    });
    if req.0.is_null() {
        bail!(
            "WinHttpOpenRequest failed: {}",
            std::io::Error::last_os_error()
        );
    }
    if !headers.is_empty() {
        let mut hdr_block = String::new();
        for (k, v) in headers {
            hdr_block.push_str(&format!("{k}: {v}\r\n"));
        }
        let hdr_w = to_wide(&hdr_block);
        unsafe {
            if WinHttpAddRequestHeaders(req.0, hdr_w.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD)
                == 0
            {
                bail!(
                    "WinHttpAddRequestHeaders failed: {}",
                    std::io::Error::last_os_error()
                );
            }
        }
    }
    let payload = body.unwrap_or(&[]);
    let opt_ptr = if payload.is_empty() {
        ptr::null()
    } else {
        payload.as_ptr().cast()
    };
    unsafe {
        if WinHttpSendRequest(
            req.0,
            ptr::null(),
            0,
            opt_ptr,
            payload.len() as u32,
            payload.len() as u32,
            0,
        ) == 0
        {
            bail!(
                "WinHttpSendRequest failed: {}",
                std::io::Error::last_os_error()
            );
        }
        if WinHttpReceiveResponse(req.0, ptr::null_mut()) == 0 {
            bail!(
                "WinHttpReceiveResponse failed: {}",
                std::io::Error::last_os_error()
            );
        }
    }
    let mut status_code: u32 = 0;
    let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status_code as *mut u32).cast(),
            &mut status_len,
            ptr::null_mut(),
        );
    }
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let mut read_len: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read_len,
            )
        };
        if ok == 0 {
            bail!(
                "WinHttpReadData failed: {}",
                std::io::Error::last_os_error()
            );
        }
        if read_len == 0 {
            break;
        }
        out.extend_from_slice(&buf[..read_len as usize]);
    }
    Ok((status_code as u16, out))
}

#[cfg(not(windows))]
fn http_request_bytes_unix(
    method: &str,
    url_str: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: std::time::Duration,
) -> Result<(u16, Vec<u8>)> {
    use anyhow::bail;
    use std::io::Write;
    use std::process::{Command, Stdio};

    let secs = timeout.as_secs().max(1).to_string();
    let mut cmd = Command::new("curl");
    cmd.args([
        "-sS",
        "-L",
        "-X",
        method,
        "--max-time",
        &secs,
        "-w",
        "\n%{http_code}",
    ]);
    for (k, v) in headers {
        cmd.arg("-H").arg(format!("{k}: {v}"));
    }
    if body.is_some() {
        cmd.args(["--data-binary", "@-"]).stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.arg(url_str)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .with_context(|| format!("failed to invoke curl for {url_str}"))?;
    if let Some(payload) = body {
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(payload)?;
        }
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("curl failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    let Some(nl) = out.stdout.iter().rposition(|&b| b == b'\n') else {
        bail!("unexpected curl output");
    };
    let status: u16 = std::str::from_utf8(&out.stdout[nl + 1..])
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    Ok((status, out.stdout[..nl].to_vec()))
}

pub(crate) fn http_request_bytes(
    method: &str,
    url_str: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: std::time::Duration,
) -> Result<(u16, Vec<u8>)> {
    #[cfg(windows)]
    {
        winhttp_request_bytes(method, url_str, headers, body, timeout)
    }
    #[cfg(not(windows))]
    {
        http_request_bytes_unix(method, url_str, headers, body, timeout)
    }
}

fn decode_base64_simple(input: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut acc = 0_u32;
    let mut bits = 0_u8;
    for b in input.bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => anyhow::bail!("invalid base64 byte"),
        };
        acc = (acc << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}

fn wrap_pcm16_as_wav(pcm: &[u8], sample_rate: u32, channels: u16) -> Vec<u8> {
    let byte_rate = sample_rate * (channels as u32) * 2;
    let block_align = channels * 2;
    let data_len = pcm.len() as u32;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36_u32 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}

pub const GEMINI_TTS_VOICES: &[(&str, &str)] = &[
    ("Kore", "Kore (Warm)"),
    ("Puck", "Puck (Upbeat)"),
    ("Charon", "Charon (Informative)"),
    ("Fenrir", "Fenrir (Excitable)"),
    ("Aoede", "Aoede (Breezy)"),
    ("Leda", "Leda (Youthful)"),
    ("Orus", "Orus (Firm)"),
    ("Zephyr", "Zephyr (Bright)"),
];

pub const ELEVENLABS_TTS_VOICES: &[(&str, &str)] = &[
    ("21m00Tcm4TlvDq8ikWAM", "Rachel"),
    ("JBFqnCBsd6RMkjVDRZzb", "George"),
    ("EXAVITQu4vr4xnSDxMaL", "Sarah"),
    ("pNInz6obpgDQGcFmaJgB", "Adam"),
    ("ErXwobaYiN019PkySvjV", "Antoni"),
];

pub const HEYGEN_TTS_VOICES: &[(&str, &str)] = &[
    ("1bd001e7e50f421d891986aad5158bc8", "Default Voice"),
];

pub fn voices_for_tts_provider(provider_id: &str) -> &'static [(&'static str, &'static str)] {
    match provider_id {
        "gemini" => GEMINI_TTS_VOICES,
        "elevenlabs" => ELEVENLABS_TTS_VOICES,
        "heygen" => HEYGEN_TTS_VOICES,
        _ => &[],
    }
}

pub fn default_voice_for_tts_provider(provider_id: &str) -> &'static str {
    match provider_id {
        "fal" => AUTO_CLONE_VOICE_ID,
        "gemini" => "Kore",
        "elevenlabs" => DEFAULT_ELEVENLABS_VOICE_ID,
        "heygen" => "1bd001e7e50f421d891986aad5158bc8",
        "kokoro" => "af_bella",
        "piper" => "en_US-lessac-medium.onnx",
        _ => AUTO_CLONE_VOICE_ID,
    }
}

/// Live or curated TTS voice option returned by `GET /v1/voices` or static provider lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsVoiceOption {
    pub voice_id: String,
    pub name: String,
    pub category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
}

impl TtsVoiceOption {
    pub fn display_label(&self) -> String {
        match self.badge.as_deref().filter(|b| !b.trim().is_empty()) {
            Some(badge) => format!("{} ({badge})", self.name),
            None => self.name.clone(),
        }
    }
}

fn elevenlabs_category_rank_and_badge(category: &str) -> (u8, Option<&'static str>) {
    match category.trim().to_ascii_lowercase().as_str() {
        "professional" => (0, Some("Pro Clone")),
        "cloned" => (1, Some("Cloned")),
        "generated" | "high_quality" => (2, Some("Custom")),
        "premade" | "" => (3, None),
        _ => (2, Some("Custom")),
    }
}

/// Parse an ElevenLabs `GET /v1/voices` JSON response, sorting the user's personal / cloned /
/// professional voices FIRST ahead of premade stock voices.
pub fn parse_elevenlabs_voices_payload(body: &[u8]) -> Result<Vec<TtsVoiceOption>> {
    let val: serde_json::Value = serde_json::from_slice(body)
        .context("ElevenLabs /v1/voices response was not valid JSON")?;
    let arr = val["voices"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("ElevenLabs /v1/voices response missing `voices` array"))?;
    let mut items: Vec<(u8, TtsVoiceOption)> = Vec::with_capacity(arr.len());
    for entry in arr {
        let Some(voice_id) = entry["voice_id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let name = entry["name"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(voice_id);
        let category = entry["category"].as_str().unwrap_or("premade").trim();
        let (rank, badge) = elevenlabs_category_rank_and_badge(category);
        items.push((
            rank,
            TtsVoiceOption {
                voice_id: voice_id.to_owned(),
                name: name.to_owned(),
                category: category.to_owned(),
                badge: badge.map(ToOwned::to_owned),
            },
        ));
    }
    items.sort_by(|(ra, a), (rb, b)| {
        ra.cmp(rb).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
    Ok(items.into_iter().map(|(_, v)| v).collect())
}

/// Format a `fal.ai` HTTP error response into a clean, human-readable message with zero
/// raw JSON braces or `"detail"` wrappers.
pub fn format_fal_http_error(operation: &str, status: u16, body: &[u8]) -> String {
    let raw = String::from_utf8_lossy(body);
    let trimmed = raw.trim();
    let mut extracted = String::new();

    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(body) {
        if let Some(arr) = val.get("detail").and_then(|d| d.as_array()) {
            for item in arr {
                if let Some(m) = item
                    .get("msg")
                    .or_else(|| item.get("message"))
                    .and_then(|v| v.as_str())
                    .or_else(|| item.as_str())
                {
                    let t = m.trim();
                    if !t.is_empty() {
                        extracted = t.to_owned();
                        break;
                    }
                }
            }
        } else if let Some(s) = val.get("detail").and_then(|d| d.as_str()) {
            extracted = s.trim().to_owned();
        } else if let Some(obj) = val.get("detail").and_then(|d| d.as_object()) {
            if let Some(m) = obj
                .get("msg")
                .or_else(|| obj.get("message"))
                .and_then(|v| v.as_str())
            {
                extracted = m.trim().to_owned();
            }
        }
        if extracted.is_empty() {
            if let Some(m) = val
                .get("message")
                .and_then(|v| v.as_str())
                .or_else(|| val.get("error").and_then(|v| v.as_str()))
                .or_else(|| {
                    val.get("error")
                        .and_then(|e| e.get("message"))
                        .and_then(|v| v.as_str())
                })
            {
                extracted = m.trim().to_owned();
            }
        }
    }

    let combined_lower = format!("{extracted} {trimmed}").to_ascii_lowercase();

    if status == 402
        || combined_lower.contains("exhausted")
        || combined_lower.contains("balance")
        || combined_lower.contains("credit")
        || combined_lower.contains("billing")
        || combined_lower.contains("insufficient")
        || combined_lower.contains("payment_required")
    {
        return format!(
            "fal.ai balance exhausted (HTTP {status}). Add credits at fal.ai/dashboard/billing."
        );
    }
    if status == 401 || status == 403 {
        return format!(
            "fal.ai rejected your API key (HTTP {status}). Check your key in AI Settings -> Voice & Lip-Sync."
        );
    }
    if status == 429 {
        return "fal.ai rate limit reached (HTTP 429). Please retry in a few seconds.".to_owned();
    }

    let candidate = if !extracted.is_empty() {
        extracted
    } else if trimmed.is_empty() || trimmed.starts_with('{') || trimmed.starts_with('<') {
        format!("Request failed (HTTP {status})")
    } else {
        trimmed.to_owned()
    };

    let mut cleaned = candidate
        .replace(['{', '}', '"', '[', ']'], " ")
        .split_whitespace()
        .filter(|tok| !tok.to_ascii_lowercase().contains("request_id"))
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() {
        cleaned = format!("Request failed (HTTP {status})");
    }

    let op = operation.trim();
    let full = if op.is_empty() {
        cleaned
    } else {
        format!("{op}: {cleaned}")
    };
    if full.chars().count() <= 160 {
        full
    } else {
        let mut out: String = full.chars().take(159).collect();
        while out.ends_with(' ') {
            out.pop();
        }
        out.push('…');
        out
    }
}

/// Upload binary bytes to `fal.ai` CDN storage (`POST /storage/upload/initiate?storage_type=fal-cdn-v3`
/// followed by `PUT <upload_url>`), returning `file_url`. Falls back cleanly to a `data:` URI when
/// `bytes.len() <= 4 MiB` and storage initiation fails.
pub fn fal_upload_bytes(
    api_key: &str,
    file_name: &str,
    content_type: &str,
    bytes: &[u8],
) -> Result<String> {
    if api_key.trim().is_empty() {
        anyhow::bail!("fal.ai API key is not configured");
    }
    let auth_hdr = format!("Key {}", api_key.trim());
    let init_payload = serde_json::json!({
        "file_name": file_name,
        "content_type": content_type,
    });
    let init_bytes = serde_json::to_vec(&init_payload)?;
    let init_res = http_request_bytes(
        "POST",
        "https://rest.alpha.fal.ai/storage/upload/initiate?storage_type=fal-cdn-v3",
        &[
            ("Authorization", auth_hdr.as_str()),
            ("Content-Type", "application/json"),
            ("Accept", "application/json"),
        ],
        Some(&init_bytes),
        std::time::Duration::from_secs(30),
    );

    let fallback_data_uri = || -> Option<String> {
        if bytes.len() <= 4 * 1024 * 1024 {
            Some(format!(
                "data:{content_type};base64,{}",
                encode_base64_simple(bytes)
            ))
        } else {
            None
        }
    };

    match init_res {
        Ok((status, resp)) if (200..300).contains(&status) => {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&resp) {
                let upload_url = val["upload_url"].as_str().map(str::trim).filter(|s| !s.is_empty());
                let file_url = val["file_url"].as_str().map(str::trim).filter(|s| !s.is_empty());
                if let (Some(up_url), Some(f_url)) = (upload_url, file_url) {
                    let put_res = http_request_bytes(
                        "PUT",
                        up_url,
                        &[("Content-Type", content_type)],
                        Some(bytes),
                        std::time::Duration::from_secs(120),
                    );
                    match put_res {
                        Ok((pst, _)) if (200..300).contains(&pst) => return Ok(f_url.to_owned()),
                        Ok((pst, pbody)) => {
                            if let Some(uri) = fallback_data_uri() {
                                return Ok(uri);
                            }
                            anyhow::bail!("{}", format_fal_http_error("fal.ai upload", pst, &pbody));
                        }
                        Err(err) => {
                            if let Some(uri) = fallback_data_uri() {
                                return Ok(uri);
                            }
                            return Err(err);
                        }
                    }
                }
            }
            if let Some(uri) = fallback_data_uri() {
                return Ok(uri);
            }
            anyhow::bail!("fal.ai storage initiate response missing upload_url/file_url");
        }
        Ok((status, resp)) => {
            if matches!(status, 401..=403) {
                anyhow::bail!("{}", format_fal_http_error("fal.ai upload", status, &resp));
            }
            if let Some(uri) = fallback_data_uri() {
                return Ok(uri);
            }
            anyhow::bail!("{}", format_fal_http_error("fal.ai upload", status, &resp));
        }
        Err(err) => {
            if let Some(uri) = fallback_data_uri() {
                return Ok(uri);
            }
            Err(err)
        }
    }
}

/// Events from a single request. Never pass credentials, URLs or provider logs to the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FalProgress {
    Uploading,
    Submitting,
    Queued(Option<u64>),
    Processing,
    Waiting,
    Downloading,
    Converting,
}

impl FalProgress {
    fn from_status(value: &serde_json::Value) -> Self {
        let status = value["status"].as_str().unwrap_or_default();
        if status.eq_ignore_ascii_case("IN_QUEUE") {
            Self::Queued(value["queue_position"].as_u64())
        } else if status.eq_ignore_ascii_case("IN_PROGRESS") {
            Self::Processing
        } else {
            Self::Waiting
        }
    }

    fn message(self) -> String {
        match self {
            Self::Uploading => "Uploading to fal.ai…".into(),
            Self::Submitting => "Sending request to fal.ai…".into(),
            Self::Queued(Some(position)) => format!("Queued on fal.ai (#{position})…"),
            Self::Queued(None) => "Queued on fal.ai…".into(),
            Self::Processing => "Processing on fal.ai…".into(),
            Self::Waiting => "Waiting for fal.ai…".into(),
            Self::Downloading => "Downloading result…".into(),
            Self::Converting => "Converting media…".into(),
        }
    }
}

const FAL_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(600);

/// Submit a request to `https://queue.fal.run/{model_path}`, poll `status_url` every 0.6 s
/// (cancellable) until `COMPLETED`, and return the final JSON result from `response_url` (or
/// return immediately if `fal.ai` responds synchronously).
pub fn fal_queue_run(
    api_key: &str,
    model_path: &str,
    payload: &serde_json::Value,
    cancel: &std::sync::atomic::AtomicBool,
    on_progress: &mut dyn FnMut(&str),
) -> Result<serde_json::Value> {
    fal_queue_run_with_progress(
        api_key,
        model_path,
        payload,
        cancel,
        &mut |event| on_progress(&event.message()),
    )
}

pub fn fal_queue_run_with_progress(
    api_key: &str,
    model_path: &str,
    payload: &serde_json::Value,
    cancel: &std::sync::atomic::AtomicBool,
    on_progress: &mut dyn FnMut(FalProgress),
) -> Result<serde_json::Value> {
    fal_queue_run_with_base(
        "https://queue.fal.run",
        api_key,
        model_path,
        payload,
        cancel,
        on_progress,
    )
}

/// Queue paths can omit a model variant. Only send credentials to the same
/// queue origin and cancel the request that was just accepted.
fn fal_cancel_url<'a>(base: &str, ticket: &'a serde_json::Value) -> Option<&'a str> {
    let url = ticket["cancel_url"].as_str()?.trim();
    let path = url.strip_prefix(base)?.strip_prefix('/')?;
    let id = ticket["request_id"].as_str()?;
    if id.is_empty() || !id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) {
        return None;
    }
    path.ends_with(&format!("/requests/{id}/cancel")).then_some(url)
}

fn fal_queue_run_with_base(
    queue_base_url: &str,
    api_key: &str,
    model_path: &str,
    payload: &serde_json::Value,
    cancel: &std::sync::atomic::AtomicBool,
    on_progress: &mut dyn FnMut(FalProgress),
) -> Result<serde_json::Value> {
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    if api_key.trim().is_empty() {
        anyhow::bail!("fal.ai API key is not configured");
    }
    if cancel.load(Ordering::Relaxed) {
        anyhow::bail!("fal.ai request cancelled");
    }
    let clean_base = queue_base_url.trim_end_matches('/');
    let clean_path = model_path.trim().trim_start_matches('/');
    let submit_url = format!("{clean_base}/{clean_path}");
    let auth_hdr = format!("Key {}", api_key.trim());
    let body_bytes = serde_json::to_vec(payload)?;

    on_progress(FalProgress::Submitting);
    // A 429 was refused before being accepted or billed, so sending it again
    // cannot pay twice. Simultaneous passages make it more likely.
    let mut retries = [1, 2, 4, 8].into_iter();
    let (status, resp) = loop {
        let reply = http_request_bytes(
            "POST",
            &submit_url,
            &[
                ("Authorization", auth_hdr.as_str()),
                ("Content-Type", "application/json"),
                ("Accept", "application/json"),
            ],
            Some(&body_bytes),
            Duration::from_secs(120),
        )?;
        let Some(wait) = retries.next().filter(|_| reply.0 == 429) else {
            break reply;
        };
        if sleep_cancellable(cancel, Duration::from_secs(wait)) {
            anyhow::bail!("fal.ai request cancelled");
        }
    };
    if !(200..300).contains(&status) {
        anyhow::bail!("{}", format_fal_http_error(clean_path, status, &resp));
    }
    let val: serde_json::Value = serde_json::from_slice(&resp)
        .with_context(|| format!("fal.ai `{clean_path}` response was not valid JSON"))?;

    let status_url_opt = val["status_url"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let response_url_opt = val["response_url"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let req_id_opt = val["request_id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let initial_status = val["status"].as_str().unwrap_or("");

    let is_queued = status_url_opt.is_some()
        || response_url_opt.is_some()
        || (req_id_opt.is_some()
            && (initial_status.eq_ignore_ascii_case("IN_QUEUE")
                || initial_status.eq_ignore_ascii_case("IN_PROGRESS")));

    if !is_queued {
        return Ok(val);
    }

    on_progress(FalProgress::from_status(&val));
    let status_url = status_url_opt.unwrap_or_else(|| {
        let rid = req_id_opt.as_deref().unwrap_or_default();
        format!("{clean_base}/{clean_path}/requests/{rid}/status")
    });
    let response_url = response_url_opt.unwrap_or_else(|| {
        let rid = req_id_opt.as_deref().unwrap_or_default();
        format!("{clean_base}/{clean_path}/requests/{rid}")
    });

    let deadline = std::time::Instant::now() + Duration::from_secs(900);
    loop {
        if cancel.load(Ordering::Relaxed) {
            // Best effort. A running model may still finish. Never resume
            // polling or apply its result if the cancel endpoint rejects us.
            if let Some(url) = fal_cancel_url(clean_base, &val) {
                let _ = http_request_bytes(
                    "PUT",
                    url,
                    &[("Authorization", auth_hdr.as_str())],
                    None,
                    Duration::from_secs(3),
                );
            }
            anyhow::bail!("fal.ai request cancelled");
        }
        if std::time::Instant::now() > deadline {
            anyhow::bail!("fal.ai `{clean_path}` timed out");
        }
        let (pst, presp) = http_request_bytes(
            "GET",
            &status_url,
            &[
                ("Authorization", auth_hdr.as_str()),
                ("Accept", "application/json"),
            ],
            None,
            Duration::from_secs(30),
        )?;
        if pst == 429 {
            // Only the status check was refused. The accepted job continues.
            sleep_cancellable(cancel, Duration::from_secs(2));
            continue;
        }
        if !(200..300).contains(&pst) {
            anyhow::bail!("{}", format_fal_http_error(clean_path, pst, &presp));
        }
        let sv: serde_json::Value = serde_json::from_slice(&presp)
            .with_context(|| format!("fal.ai `{clean_path}` status was not valid JSON"))?;
        let st_str = sv["status"].as_str().unwrap_or("");
        if st_str.eq_ignore_ascii_case("COMPLETED") {
            break;
        }
        if st_str.eq_ignore_ascii_case("FAILED")
            || st_str.eq_ignore_ascii_case("CANCELLED")
            || st_str.eq_ignore_ascii_case("ERROR")
        {
            let detail = sv["error"]
                .as_str()
                .or_else(|| sv["detail"].as_str())
                .unwrap_or(st_str);
            anyhow::bail!("fal.ai `{clean_path}` failed: {detail}");
        }
        on_progress(FalProgress::from_status(&sv));
        sleep_cancellable(cancel, FAL_POLL_INTERVAL);
    }

    on_progress(FalProgress::Downloading);
    let (rst, rbody) = http_request_bytes(
        "GET",
        &response_url,
        &[
            ("Authorization", auth_hdr.as_str()),
            ("Accept", "application/json"),
        ],
        None,
        Duration::from_secs(60),
    )?;
    if !(200..300).contains(&rst) {
        anyhow::bail!("{}", format_fal_http_error(clean_path, rst, &rbody));
    }
    let result_val: serde_json::Value = serde_json::from_slice(&rbody)
        .with_context(|| format!("fal.ai `{clean_path}` final payload was not valid JSON"))?;
    Ok(result_val)
}

/// Shared between timeline source selection and the actual lip-sync extraction.
pub fn lipsync_segment_duration(target_dur_sec: f64) -> f64 {
    target_dur_sec.clamp(2.5, 8.0)
}

/// Extract a clean H.264 camera segment scaled to the requested resolution.
pub fn extract_webcam_segment_mp4_with_resolution(
    ffmpeg: &Path,
    webcam_path: &Path,
    cut_source_sec: f64,
    target_dur_sec: f64,
    max_height: u32,
    out_mp4: &Path,
) -> Result<()> {
    if !webcam_path.is_file() {
        anyhow::bail!(
            "webcam recording file does not exist: {}",
            webcam_path.display()
        );
    }
    if let Some(parent) = out_mp4.parent() {
        fs::create_dir_all(parent)?;
    }
    let seg_dur = target_dur_sec;
    let start_sec = (cut_source_sec - seg_dur).max(0.0);
    let h_cap = max_height.clamp(240, 2160) & !1;
    let vf = format!("scale=-2:'min({h_cap},trunc(ih/2)*2)',format=yuv420p");
    let mut cmd = std::process::Command::new(ffmpeg);
    configure_hidden_command(&mut cmd);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error"]);
    if start_sec > 0.02 {
        cmd.args(["-ss", &format!("{start_sec:.3}")]);
    }
    cmd.arg("-i").arg(webcam_path);
    cmd.args(["-t", &format!("{seg_dur:.3}"), "-vf", &vf]);
    cmd.args(select_scrub_h264_encoder_args(ffmpeg));
    cmd.args(["-pix_fmt", "yuv420p", "-an", "-movflags", "+faststart"])
        .arg(out_mp4);
    let out = cmd
        .output()
        .with_context(|| format!("failed to invoke {}", ffmpeg.display()))?;
    if !out.status.success() || !out_mp4.is_file() {
        anyhow::bail!(
            "ffmpeg webcam segment extract failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

fn fal_normalize_chatterbox_lang(lang_hint: Option<&str>, text: &str) -> &'static str {
    match lang_hint.map(str::trim).unwrap_or("").to_ascii_lowercase().as_str() {
        "fr" | "french" => "french",
        "en" | "english" => "english",
        "es" | "spanish" => "spanish",
        "de" | "german" => "german",
        "ja" | "japanese" => "japanese",
        "ar" | "arabic" => "arabic",
        "it" | "italian" => "italian",
        "pt" | "portuguese" => "portuguese",
        "nl" | "dutch" => "dutch",
        "pl" | "polish" => "polish",
        "ru" | "russian" => "russian",
        "ko" | "korean" => "korean",
        "zh" | "chinese" => "chinese",
        "tr" | "turkish" => "turkish",
        "hi" | "hindi" => "hindi",
        "sv" | "swedish" => "swedish",
        _ => {
            let has_fr_accents = text.chars().any(|c| {
                matches!(
                    c,
                    'é' | 'è' | 'ê' | 'ë' | 'à' | 'â' | 'ç' | 'ô' | 'ù' | 'û' | 'î' | 'ï' | 'œ'
                )
            });
            if has_fr_accents {
                "french"
            } else {
                "english"
            }
        }
    }
}

fn fal_normalize_qwen_lang(lang_hint: Option<&str>) -> &'static str {
    match lang_hint.map(str::trim).unwrap_or("").to_ascii_lowercase().as_str() {
        "fr" | "french" => "French",
        "en" | "english" => "English",
        "es" | "spanish" => "Spanish",
        "de" | "german" => "German",
        "ja" | "japanese" => "Japanese",
        "zh" | "chinese" => "Chinese",
        "ko" | "korean" => "Korean",
        "it" | "italian" => "Italian",
        "pt" | "portuguese" => "Portuguese",
        "ru" | "russian" => "Russian",
        _ => "Auto",
    }
}

fn is_url_or_data_uri(s: &str) -> bool {
    let t = s.trim();
    t.starts_with("https://") || t.starts_with("http://") || t.starts_with("data:")
}

/// Build the `fal-ai/minimax/speech-2.8-hd` request JSON (`Wise_Woman` fallback if no cloned voice).
pub fn build_fal_minimax_tts_payload(text: &str, voice_id: &str) -> serde_json::Value {
    let trimmed = voice_id.trim();
    let eff_voice = if trimmed.is_empty()
        || trimmed == AUTO_CLONE_VOICE_ID
        || is_url_or_data_uri(trimmed)
    {
        "Wise_Woman"
    } else {
        trimmed
    };
    serde_json::json!({
        "prompt": text,
        "voice_setting": {
            "voice_id": eff_voice,
            "emotion": "neutral"
        },
        "audio_setting": {
            "sample_rate": 32000,
            "format": "mp3",
            "channel": 1
        },
        "language_boost": "auto"
    })
}

/// Build the `fal-ai/chatterbox/text-to-speech/multilingual` request JSON.
pub fn build_fal_chatterbox_tts_payload(
    text: &str,
    voice_or_url: &str,
    language_hint: Option<&str>,
) -> serde_json::Value {
    let trimmed = voice_or_url.trim();
    if is_url_or_data_uri(trimmed) {
        let lang = fal_normalize_chatterbox_lang(language_hint, text);
        serde_json::json!({
            "text": text,
            "voice": trimmed,
            "custom_audio_language": lang
        })
    } else {
        let preset_voice = if trimmed.eq_ignore_ascii_case("fr")
            || trimmed.eq_ignore_ascii_case("french")
        {
            "french"
        } else if trimmed.eq_ignore_ascii_case("en") || trimmed.eq_ignore_ascii_case("english") {
            "english"
        } else {
            fal_normalize_chatterbox_lang(language_hint, text)
        };
        serde_json::json!({
            "text": text,
            "voice": preset_voice
        })
    }
}

/// Build the `fal-ai/qwen-3-tts/text-to-speech/1.7b` request JSON.
pub fn build_fal_qwen3_tts_payload(
    text: &str,
    voice_or_embedding_url: &str,
    language_hint: Option<&str>,
) -> serde_json::Value {
    let trimmed = voice_or_embedding_url.trim();
    let language = fal_normalize_qwen_lang(language_hint);
    if is_url_or_data_uri(trimmed) {
        serde_json::json!({
            "text": text,
            "speaker_voice_embedding_file_url": trimmed,
            "language": language
        })
    } else {
        serde_json::json!({
            "text": text,
            "voice": "Vivian",
            "language": language
        })
    }
}

/// Build the `elevenlabs/tts/eleven-v4-turbo` & `elevenlabs/tts/eleven-v4` request JSON on `fal.ai`.
pub fn build_fal_elevenlabs_tts_payload(text: &str) -> serde_json::Value {
    serde_json::json!({
        "text": text
    })
}

/// Resolve `(fal_endpoint_path, uses_real_webcam_video)` for curated `fal.ai` PiP video models.
pub fn fal_video_model_endpoint(video_model: &str) -> (&'static str, bool) {
    match video_model.trim() {
        "sync-lipsync-v2-pro" => ("fal-ai/sync-lipsync/v2/pro", true),
        "sync-lipsync-1.9" => ("fal-ai/sync-lipsync", true),
        "omnihuman-v1.5" => ("fal-ai/bytedance/omnihuman/v1.5", false),
        "kling-avatar-v2-pro" => ("fal-ai/kling-video/ai-avatar/v2/pro", false),
        "creatify-aurora" => ("fal-ai/creatify/aurora", false),
        _ => ("fal-ai/sync-lipsync/v2", true),
    }
}

/// Build the `fal-ai/sync-lipsync/*` request JSON with configurable `sync_mode` (`bounce` | `loop` | `cut_off`).
pub fn build_fal_lipsync_video_payload(
    video_url: &str,
    audio_url: &str,
    sync_mode: &str,
) -> serde_json::Value {
    serde_json::json!({
        "video_url": video_url,
        "audio_url": audio_url,
        "sync_mode": fal_normalize_lipsync_mode(sync_mode)
    })
}

/// Build the Pipeline B Image-to-Video talking avatar request JSON (`OmniHuman v1.5`, `Kling Avatar v2 Pro`,
/// `Creatify Aurora`) with configurable resolution and optional style/environment prompt.
pub fn build_fal_avatar_video_payload_with_prompt(
    image_url: &str,
    audio_url: &str,
    resolution: &str,
    prompt: Option<&str>,
) -> serde_json::Value {
    let mut obj = serde_json::json!({
        "image_url": image_url,
        "audio_url": audio_url,
        "resolution": fal_normalize_video_resolution(resolution)
    });
    if let Some(p) = prompt.map(str::trim).filter(|s| !s.is_empty()) {
        obj["prompt"] = serde_json::json!(p);
    }
    obj
}

/// Build the `fal-ai/bytedance/omnihuman/v1.5` & `fal-ai/creatify/aurora` request JSON with configurable resolution.
pub fn build_fal_avatar_video_payload(
    image_url: &str,
    audio_url: &str,
    resolution: &str,
) -> serde_json::Value {
    build_fal_avatar_video_payload_with_prompt(image_url, audio_url, resolution, None)
}

/// Ensure a speaker sample WAV meets a minimum duration (e.g. MiniMax voice-clone requires >= 10s).
/// If `measure_wav_duration_sec` is in `[0.5, min_sec)`, cleanly loops/extends it via FFmpeg to
/// `>= (min_sec + 1.0).max(11.5)` seconds (`44.1 kHz` mono PCM16) and returns the extended path.
pub fn ensure_min_wav_duration(ffmpeg: &Path, wav_path: &Path, min_sec: f64) -> Result<PathBuf> {
    let wav_bytes = fs::read(wav_path)?;
    let Some(dur) = measure_wav_duration_sec(&wav_bytes) else {
        return Ok(wav_path.to_path_buf());
    };
    if dur < 0.5 || dur >= min_sec {
        return Ok(wav_path.to_path_buf());
    }
    let target_sec = (min_sec + 1.0).max(11.5);
    let stem = wav_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("sample");
    let ext_wav = wav_path.with_file_name(format!("{stem}_ext.wav"));
    let mut cmd = std::process::Command::new(ffmpeg);
    configure_hidden_command(&mut cmd);
    let out = cmd
        .args(["-y", "-hide_banner", "-loglevel", "error", "-stream_loop", "-1", "-i"])
        .arg(wav_path)
        .args([
            "-t",
            &format!("{target_sec:.2}"),
            "-ar",
            "44100",
            "-ac",
            "1",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&ext_wav)
        .output()
        .with_context(|| format!("failed to spawn {}", ffmpeg.display()))?;
    if !out.status.success() {
        let _ = fs::remove_file(&ext_wav);
        anyhow::bail!(
            "ffmpeg WAV extend failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(ext_wav)
}

/// Clone a speaker's voice from an extracted recording WAV on `fal.ai`:
/// - `"minimax-2.8-hd"` -> returns reusable `custom_voice_id`
/// - `"qwen3-tts-1.7b"` -> returns `speaker_embedding.url` (`.safetensors`)
/// - `"chatterbox-multilingual"` -> returns uploaded reference `audio_url`
/// - `"elevenlabs-v4-turbo" | "elevenlabs-v4"` -> preset voice (`Ok(String::new())`, no cloning call)
pub fn fal_clone_voice_from_recording(
    api_key: &str,
    voice_model: &str,
    wav_path: &Path,
    reference_text: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
    on_progress: &mut dyn FnMut(&str),
) -> Result<String> {
    fal_clone_voice_with_progress(
        api_key,
        voice_model,
        wav_path,
        reference_text,
        cancel,
        &mut |event| on_progress(&event.message()),
    )
}

pub fn fal_clone_voice_with_progress(
    api_key: &str,
    voice_model: &str,
    wav_path: &Path,
    reference_text: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
    on_progress: &mut dyn FnMut(FalProgress),
) -> Result<String> {
    let trimmed_model = voice_model.trim();
    if matches!(trimmed_model, "elevenlabs-v4-turbo" | "elevenlabs-v4") {
        return Ok(String::new());
    }
    if api_key.trim().is_empty() {
        anyhow::bail!("fal.ai API key is not configured");
    }
    if !wav_path.is_file() {
        anyhow::bail!("voice sample WAV not found: {}", wav_path.display());
    }
    let is_minimax = !matches!(trimmed_model, "chatterbox-multilingual" | "qwen3-tts-1.7b");
    let mut temp_extended: Option<PathBuf> = None;
    let effective_wav = if is_minimax {
        if let Some(ffmpeg) = find_ffmpeg_binary() {
            match ensure_min_wav_duration(&ffmpeg, wav_path, 10.5) {
                Ok(p) if p != wav_path => {
                    temp_extended = Some(p.clone());
                    p
                }
                _ => wav_path.to_path_buf(),
            }
        } else {
            wav_path.to_path_buf()
        }
    } else {
        wav_path.to_path_buf()
    };
    let wav_bytes_res = fs::read(&effective_wav);
    if let Some(tmp) = temp_extended {
        let _ = fs::remove_file(tmp);
    }
    let wav_bytes = wav_bytes_res?;
    if wav_bytes.len() < 1024 {
        anyhow::bail!("voice sample WAV is empty or invalid");
    }
    on_progress(FalProgress::Uploading);
    let audio_url = fal_upload_bytes(api_key, "recording_sample.wav", "audio/wav", &wav_bytes)?;

    match trimmed_model {
        "chatterbox-multilingual" => Ok(audio_url),
        "qwen3-tts-1.7b" => {
            let mut payload = serde_json::json!({ "audio_url": audio_url });
            if let Some(ref_txt) = reference_text.map(str::trim).filter(|s| !s.is_empty()) {
                payload["reference_text"] = serde_json::Value::String(ref_txt.to_owned());
            }
            let res = fal_queue_run_with_progress(
                api_key,
                "fal-ai/qwen-3-tts/clone-voice/1.7b",
                &payload,
                cancel,
                on_progress,
            )?;
            let emb_url = res["speaker_embedding"]["url"]
                .as_str()
                .or_else(|| res["speaker_embedding_url"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    anyhow::anyhow!("fal.ai Qwen3-TTS voice clone response missing speaker_embedding.url")
                })?;
            Ok(emb_url.to_owned())
        }
        _ => {
            let payload = serde_json::json!({ "audio_url": audio_url });
            let res = fal_queue_run_with_progress(
                api_key,
                "fal-ai/minimax/voice-clone",
                &payload,
                cancel,
                on_progress,
            )?;
            let voice_id = res["custom_voice_id"]
                .as_str()
                .or_else(|| res["voice_id"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    anyhow::anyhow!("fal.ai MiniMax voice clone response missing custom_voice_id")
                })?;
            Ok(voice_id.to_owned())
        }
    }
}

/// Format an ElevenLabs HTTP error response into a clean, human-readable message with zero
/// raw JSON braces, `"detail"` wrappers, or `"request_id"` leakage (`#295`).
pub fn format_elevenlabs_http_error(operation: &str, status: u16, body: &[u8]) -> String {
    let raw = String::from_utf8_lossy(body);
    let trimmed = raw.trim();
    let mut detail_status = String::new();
    let mut detail_code = String::new();
    let mut detail_msg = String::new();

    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(body) {
        if let Some(obj) = val.get("detail").and_then(|d| d.as_object()) {
            if let Some(s) = obj.get("status").and_then(|x| x.as_str()) {
                detail_status = s.trim().to_owned();
            }
            if let Some(c) = obj
                .get("code")
                .or_else(|| obj.get("type"))
                .and_then(|x| x.as_str())
            {
                detail_code = c.trim().to_owned();
            }
            if let Some(m) = obj.get("message").and_then(|x| x.as_str()) {
                detail_msg = m.trim().to_owned();
            }
        } else if let Some(s) = val.get("detail").and_then(|x| x.as_str()) {
            detail_msg = s.trim().to_owned();
        }
        if detail_status.is_empty() {
            if let Some(s) = val.get("status").and_then(|x| x.as_str()) {
                detail_status = s.trim().to_owned();
            }
        }
        if detail_code.is_empty() {
            if let Some(c) = val
                .get("code")
                .or_else(|| val.get("type"))
                .and_then(|x| x.as_str())
            {
                detail_code = c.trim().to_owned();
            }
        }
        if detail_msg.is_empty() {
            if let Some(m) = val
                .get("message")
                .or_else(|| val.get("error"))
                .and_then(|x| x.as_str())
            {
                detail_msg = m.trim().to_owned();
            }
        }
    }

    let combined_lower = format!(
        "{} {} {} {}",
        detail_status, detail_code, detail_msg, trimmed
    )
    .to_ascii_lowercase();

    if detail_status.eq_ignore_ascii_case("missing_permissions")
        || detail_code.eq_ignore_ascii_case("missing_permissions")
        || combined_lower.contains("missing_permissions")
        || combined_lower.contains("missing the permission")
    {
        if combined_lower.contains("voices_write") {
            return "Auto-clone needs the 'Voices -> Write' permission on your ElevenLabs key. Open Setup Guide to see the exact toggles.".to_owned();
        }
        if combined_lower.contains("voices_read") {
            return "Listing voices needs the 'Voices -> Read' permission on your ElevenLabs key. Open Setup Guide to see the exact toggles.".to_owned();
        }
        if combined_lower.contains("text_to_speech") {
            return "Voice generation needs the 'Text to Speech -> Access' permission on your ElevenLabs key. Open Setup Guide to see the exact toggles.".to_owned();
        }
        if combined_lower.contains("user_read") {
            return "Plan diagnostics need the 'User -> Read' permission on your ElevenLabs key. Open Setup Guide to see the exact toggles.".to_owned();
        }
        if combined_lower.contains("flows")
            || combined_lower.contains("video")
            || combined_lower.contains("image")
        {
            return "Webcam avatar animation needs the 'Image & Video -> Access' permission on your ElevenLabs key. Open Setup Guide to see the exact toggles.".to_owned();
        }
        return "Your ElevenLabs key is missing a required permission. Open Setup Guide to see the exact toggles.".to_owned();
    }
    if detail_code.eq_ignore_ascii_case("paid_plan_required")
        || detail_status.eq_ignore_ascii_case("paid_plan_required")
        || combined_lower.contains("paid_plan_required")
        || combined_lower.contains("pro plan")
    {
        return "Webcam avatar animation requires an ElevenLabs Pro plan or above (your current plan doesn't include /v1/flows/video).".to_owned();
    }
    if detail_code.eq_ignore_ascii_case("quota_exceeded")
        || detail_status.eq_ignore_ascii_case("quota_exceeded")
        || combined_lower.contains("quota")
        || combined_lower.contains("credit")
    {
        return "ElevenLabs credit balance exhausted (HTTP 402). Check your credits on elevenlabs.io.".to_owned();
    }
    if status == 401 {
        return "ElevenLabs rejected your API key (HTTP 401). Check your key in AI Settings -> Voice & Lip-Sync, or open Setup Guide.".to_owned();
    }
    if status == 402 || combined_lower.contains("payment_required") {
        return "ElevenLabs plan or billing limit reached (HTTP 402). Check your plan on elevenlabs.io.".to_owned();
    }
    if status == 429 {
        return "ElevenLabs rate limit reached (HTTP 429). Please retry in a few seconds.".to_owned();
    }

    let candidate = if !detail_msg.is_empty() {
        detail_msg
    } else if trimmed.is_empty() || trimmed.starts_with('{') || trimmed.starts_with('<') {
        format!("Request failed (HTTP {status})")
    } else {
        trimmed.to_owned()
    };

    // Strip any stray JSON syntax / request_id artifacts and normalize whitespace.
    let mut cleaned = candidate
        .replace(['{', '}', '"'], " ")
        .split_whitespace()
        .filter(|tok| !tok.to_ascii_lowercase().contains("request_id"))
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() {
        cleaned = format!("Request failed (HTTP {status})");
    }

    let op = operation.trim();
    let full = if op.is_empty() {
        cleaned
    } else {
        format!("{op}: {cleaned}")
    };
    if full.chars().count() <= 160 {
        full
    } else {
        let mut out: String = full.chars().take(159).collect();
        while out.ends_with(' ') {
            out.pop();
        }
        out.push('…');
        out
    }
}

/// Fetch the user's real ElevenLabs account voices (`GET https://api.elevenlabs.io/v1/voices`),
/// sorted with Professional/Instant Clones first so personal voices appear at the top of the UI.
pub fn fetch_elevenlabs_voices(api_key: &str) -> Result<Vec<TtsVoiceOption>> {
    if api_key.trim().is_empty() {
        anyhow::bail!("ElevenLabs API key is not configured");
    }
    let (status, resp) = http_request_bytes(
        "GET",
        "https://api.elevenlabs.io/v1/voices",
        &[("xi-api-key", api_key), ("Accept", "application/json")],
        None,
        std::time::Duration::from_secs(20),
    )?;
    if !(200..300).contains(&status) {
        anyhow::bail!(
            "{}",
            format_elevenlabs_http_error("ElevenLabs voices", status, &resp)
        );
    }
    parse_elevenlabs_voices_payload(&resp)
}

/// Live plan and permission diagnostic summary for a saved ElevenLabs API key (`#314`).
/// Never stores or logs the API key.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElevenLabsKeyCapabilities {
    pub valid_key: bool,
    pub has_voices_read: bool,
    pub voice_count: Option<usize>,
    pub has_user_read: bool,
    pub tier: Option<String>,
    pub character_count: Option<u64>,
    pub character_limit: Option<u64>,
    pub supports_pip_avatar: Option<bool>,
    pub error_hint: Option<String>,
}

fn format_elevenlabs_tier_label(tier: &str) -> String {
    tier.split(['_', '-'])
        .filter(|s| !s.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut s = first.to_uppercase().to_string();
                    s.push_str(&chars.as_str().to_ascii_lowercase());
                    s
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parse `GET https://api.elevenlabs.io/v1/user/subscription` JSON into
/// `(tier, character_count, character_limit, supports_pip_avatar)`.
pub fn parse_elevenlabs_subscription_payload(
    body: &[u8],
) -> Option<(String, Option<u64>, Option<u64>, bool)> {
    let val: serde_json::Value = serde_json::from_slice(body).ok()?;
    let tier = val
        .get("tier")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_owned();
    let character_count = val.get("character_count").and_then(|v| v.as_u64());
    let character_limit = val.get("character_limit").and_then(|v| v.as_u64());
    let supports_pip = matches!(
        tier.to_ascii_lowercase().as_str(),
        "pro" | "scale" | "business" | "enterprise" | "growing_business"
    );
    Some((tier, character_count, character_limit, supports_pip))
}

impl ElevenLabsKeyCapabilities {
    /// Crisp 1-line status string displayed in `AI Settings -> Voice & Lip-Sync`.
    pub fn summary_line(&self) -> String {
        if !self.valid_key {
            return self
                .error_hint
                .clone()
                .unwrap_or_else(|| "API key could not be verified — open Setup Guide".to_owned());
        }
        let mut parts = vec!["Key active".to_owned()];
        if let Some(n) = self.voice_count {
            parts.push(format!("{n} voice{}", if n == 1 { "" } else { "s" }));
        } else if !self.has_voices_read {
            parts.push("Enable Voices -> Read".to_owned());
        }
        if let Some(tier) = self.tier.as_deref() {
            let label = format_elevenlabs_tier_label(tier);
            if self.supports_pip_avatar == Some(true) {
                parts.push(format!("Plan: {label} (PiP avatar ready)"));
            } else {
                parts.push(format!("Plan: {label} (PiP avatar requires Pro+)"));
            }
        } else if !self.has_user_read {
            parts.push("Enable User -> Read for plan info".to_owned());
        }
        parts.join(" · ")
    }
}

/// Probe `GET /v1/voices` and `GET /v1/user/subscription` with a short 8s timeout to verify key
/// validity, voice access, and ElevenLabs plan tier for PiP avatar readiness. Never logs `api_key`.
pub fn probe_elevenlabs_key_capabilities(api_key: &str) -> ElevenLabsKeyCapabilities {
    let mut caps = ElevenLabsKeyCapabilities::default();
    if api_key.trim().is_empty() {
        caps.error_hint = Some("No ElevenLabs API key saved.".to_owned());
        return caps;
    }
    let timeout = std::time::Duration::from_secs(8);
    let headers = [("xi-api-key", api_key), ("Accept", "application/json")];

    match http_request_bytes(
        "GET",
        "https://api.elevenlabs.io/v1/voices",
        &headers,
        None,
        timeout,
    ) {
        Ok((status, resp)) if (200..300).contains(&status) => {
            caps.valid_key = true;
            caps.has_voices_read = true;
            caps.voice_count = parse_elevenlabs_voices_payload(&resp).ok().map(|v| v.len());
        }
        Ok((status, resp)) => {
            let lower = String::from_utf8_lossy(&resp).to_ascii_lowercase();
            if status == 401 && lower.contains("missing_permissions") {
                caps.valid_key = true;
                caps.has_voices_read = false;
                caps.error_hint = Some(format_elevenlabs_http_error("Voices", status, &resp));
            } else {
                caps.valid_key = false;
                caps.error_hint = Some(format_elevenlabs_http_error("Key check", status, &resp));
                return caps;
            }
        }
        Err(_) => {
            caps.valid_key = false;
            caps.error_hint =
                Some("Could not reach elevenlabs.io (check internet connection).".to_owned());
            return caps;
        }
    }

    if let Ok((status, resp)) = http_request_bytes(
        "GET",
        "https://api.elevenlabs.io/v1/user/subscription",
        &headers,
        None,
        timeout,
    ) {
        if (200..300).contains(&status) {
            caps.has_user_read = true;
            if let Some((tier, char_count, char_limit, supports_pip)) =
                parse_elevenlabs_subscription_payload(&resp)
            {
                caps.tier = Some(tier);
                caps.character_count = char_count;
                caps.character_limit = char_limit;
                caps.supports_pip_avatar = Some(supports_pip);
            }
        } else {
            // `401 missing_permissions user_read` or non-2xx cleanly leaves `has_user_read = false`
            // without invalidating the key.
            caps.has_user_read = false;
        }
    }
    caps
}

/// Extract up to `max_duration_sec` (e.g. 30–45s) of clean 44.1 kHz mono PCM16 WAV speech audio
/// starting at `start_sec` from a recording file for ElevenLabs Instant Voice Cloning (`POST /v1/voices/add`).
pub fn extract_voice_clone_sample_wav(
    source_media: &Path,
    out_wav: &Path,
    start_sec: f64,
    max_duration_sec: f64,
) -> Result<f64> {
    if !source_media.is_file() {
        anyhow::bail!(
            "recording source file does not exist: {}",
            source_media.display()
        );
    }
    let ffmpeg = find_ffmpeg_binary()
        .ok_or_else(|| anyhow::anyhow!("bundled `ffmpeg` binary not found for voice clone sample"))?;
    if let Some(parent) = out_wav.parent() {
        fs::create_dir_all(parent)?;
    }
    let dur_limit = max_duration_sec.clamp(5.0, 60.0);
    let seek_start = start_sec.max(0.0);

    // First attempt trims leading silence gently; if that removes too much audio (e.g. quiet mic),
    // fall back cleanly to raw slice extraction from `seek_start`.
    let run_extract = |strip_silence: bool| -> Result<f64> {
        let mut cmd = std::process::Command::new(&ffmpeg);
        configure_hidden_command(&mut cmd);
        cmd.args(["-y", "-hide_banner", "-loglevel", "error"]);
        if seek_start > 0.05 {
            cmd.args(["-ss", &format!("{seek_start:.3}")]);
        }
        cmd.arg("-i").arg(source_media);
        if strip_silence {
            cmd.args([
                "-af",
                "silenceremove=start_periods=1:start_silence=0.15:start_threshold=-42dB",
            ]);
        }
        let out = cmd
            .args([
                "-t",
                &format!("{dur_limit:.2}"),
                "-vn",
                "-ac",
                "1",
                "-ar",
                "44100",
                "-c:a",
                "pcm_s16le",
            ])
            .arg(out_wav)
            .output()
            .with_context(|| format!("failed to spawn {}", ffmpeg.display()))?;
        if !out.status.success() || !out_wav.is_file() {
            anyhow::bail!(
                "ffmpeg voice clone sample extract failed ({}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        let bytes = fs::read(out_wav)?;
        let dur = measure_wav_duration_sec(&bytes)
            .ok_or_else(|| anyhow::anyhow!("extracted voice sample WAV has no audio stream"))?;
        if dur < 1.0 {
            anyhow::bail!("extracted sample too short ({dur:.2}s)");
        }
        Ok(dur)
    };

    run_extract(true).or_else(|_| run_extract(false))
}

/// Extract an exact, un-trimmed audio slice `[start_sec .. start_sec + duration_sec]` into a 48 kHz
/// mono PCM16 WAV (preserving leading silence so avatar lip-sync aligns frame-accurately with the
/// clip's existing recorded narration).
pub fn extract_exact_audio_slice_wav(
    source_media: &Path,
    out_wav: &Path,
    start_sec: f64,
    duration_sec: f64,
) -> Result<f64> {
    if !source_media.is_file() {
        anyhow::bail!(
            "recording source file does not exist: {}",
            source_media.display()
        );
    }
    let ffmpeg = find_ffmpeg_binary()
        .ok_or_else(|| anyhow::anyhow!("bundled `ffmpeg` binary not found for audio extraction"))?;
    if let Some(parent) = out_wav.parent() {
        fs::create_dir_all(parent)?;
    }
    let seek_start = start_sec.max(0.0);
    let dur_limit = duration_sec.clamp(0.5, 60.0);
    let mut cmd = std::process::Command::new(&ffmpeg);
    configure_hidden_command(&mut cmd);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error"]);
    if seek_start > 0.01 {
        cmd.args(["-ss", &format!("{seek_start:.3}")]);
    }
    let out = cmd
        .arg("-i")
        .arg(source_media)
        .args([
            "-t",
            &format!("{dur_limit:.3}"),
            "-vn",
            "-ac",
            "1",
            "-ar",
            "48000",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(out_wav)
        .output()
        .with_context(|| format!("failed to spawn {}", ffmpeg.display()))?;
    if !out.status.success() || !out_wav.is_file() {
        anyhow::bail!(
            "clip has no extractable audio track ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let bytes = fs::read(out_wav)?;
    let dur = measure_wav_duration_sec(&bytes)
        .ok_or_else(|| anyhow::anyhow!("extracted clip WAV has no audio stream"))?;
    if dur < 0.35 {
        anyhow::bail!("clip audio is too short ({dur:.2}s)");
    }
    Ok(dur)
}

/// Delete a temporary or project-cached cloned voice from ElevenLabs (`DELETE /v1/voices/{voice_id}`).
/// Treats HTTP 2xx and 404 (already deleted) as success so cleanup is cleanly idempotent.
pub fn delete_elevenlabs_voice(api_key: &str, voice_id: &str) -> Result<()> {
    if api_key.trim().is_empty() {
        anyhow::bail!("ElevenLabs API key is not configured");
    }
    let clean_id = voice_id.trim();
    if clean_id.is_empty() || clean_id == AUTO_CLONE_VOICE_ID {
        anyhow::bail!("invalid ElevenLabs voice_id for deletion");
    }
    let url = format!("https://api.elevenlabs.io/v1/voices/{clean_id}");
    let (status, resp) = http_request_bytes(
        "DELETE",
        &url,
        &[("xi-api-key", api_key), ("Accept", "application/json")],
        None,
        std::time::Duration::from_secs(20),
    )?;
    if (200..300).contains(&status) || status == 404 {
        return Ok(());
    }
    anyhow::bail!(
        "{}",
        format_elevenlabs_http_error("Delete ElevenLabs voice", status, &resp)
    );
}

/// Create an Instant Voice Clone on ElevenLabs (`POST https://api.elevenlabs.io/v1/voices/add`)
/// from a clean WAV sample (`multipart/form-data`: `name`, `remove_background_noise=true`, `files`).
pub fn clone_elevenlabs_voice(
    api_key: &str,
    name: &str,
    wav_path: &Path,
) -> Result<TtsVoiceOption> {
    if api_key.trim().is_empty() {
        anyhow::bail!("ElevenLabs API key is not configured");
    }
    if !wav_path.is_file() {
        anyhow::bail!("voice sample WAV not found: {}", wav_path.display());
    }
    let clean_name = {
        let t = name.trim();
        if t.is_empty() {
            "OpenScreen Recording Voice"
        } else {
            t
        }
    };
    let wav_bytes = fs::read(wav_path)?;
    if wav_bytes.len() < 1024 {
        anyhow::bail!("voice sample WAV is empty or invalid");
    }
    let boundary = format!(
        "----OpenScreenVoiceClone{}",
        openscreen_core::store::next_unique_id("ivc")
    );
    let ctype_hdr = format!("multipart/form-data; boundary={boundary}");
    let body = build_multipart_body(
        &boundary,
        &[("name", clean_name), ("remove_background_noise", "true")],
        "files",
        "recording_sample.wav",
        "audio/wav",
        &wav_bytes,
    );
    let (status, resp) = http_request_bytes(
        "POST",
        "https://api.elevenlabs.io/v1/voices/add",
        &[
            ("xi-api-key", api_key),
            ("Content-Type", &ctype_hdr),
            ("Accept", "application/json"),
        ],
        Some(&body),
        std::time::Duration::from_secs(90),
    )?;
    if !(200..300).contains(&status) {
        anyhow::bail!(
            "{}",
            format_elevenlabs_http_error("Auto-clone voice", status, &resp)
        );
    }
    let val: serde_json::Value = serde_json::from_slice(&resp)
        .context("ElevenLabs /v1/voices/add response was not valid JSON")?;
    let voice_id = val["voice_id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("ElevenLabs /v1/voices/add response missing `voice_id`"))?;
    Ok(TtsVoiceOption {
        voice_id: voice_id.to_owned(),
        name: clean_name.to_owned(),
        category: "cloned".into(),
        badge: Some("Cloned".into()),
    })
}

fn encode_base64_simple(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i] as u32;
        let b1 = if i + 1 < input.len() { input[i + 1] as u32 } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if i + 2 < input.len() {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        i += 3;
    }
    out
}

fn build_multipart_body(
    boundary: &str,
    fields: &[(&str, &str)],
    file_field: &str,
    filename: &str,
    content_type: &str,
    data: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 512);
    for (k, v) in fields {
        out.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")
                .as_bytes(),
        );
    }
    out.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{file_field}\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    out.extend_from_slice(data);
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    out
}

/// Locate a usable `ffmpeg` binary (env override, bundled next to exe, repo thirdparty, or PATH).
pub fn find_ffmpeg_binary() -> Option<PathBuf> {
    if let Ok(env_bin) = std::env::var("OPENSCREEN_FFMPEG_BIN") {
        let p = PathBuf::from(env_bin.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    let names: &[&str] = if cfg!(windows) {
        &["ffmpeg-shared.exe", "ffmpeg.exe", "ffmpeg-shared", "ffmpeg"]
    } else {
        &["ffmpeg-shared", "ffmpeg"]
    };
    if let Some(found) = find_binary_candidate(names) {
        return Some(found);
    }
    // Check dev repo thirdparty FFmpeg directories relative to exe and cwd.
    let mut roots = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().take(6) {
            roots.push(anc.to_path_buf());
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors().take(4) {
            roots.push(anc.to_path_buf());
        }
    }
    for root in roots {
        for rel in [
            "thirdparty/ffmpeg-n8.1.2-win64-lgpl-shared/bin/ffmpeg.exe",
            "crates/thirdparty/ffmpeg-n8.1.2-win64-lgpl-shared/bin/ffmpeg.exe",
            "thirdparty/ffmpeg/bin/ffmpeg.exe",
            "electron/native/bin/win32-x64/ffmpeg.exe",
            "electron/native/bin/darwin-arm64/ffmpeg",
            "electron/native/bin/linux-x64/ffmpeg",
        ] {
            let cand = root.join(rel);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

pub(crate) fn configure_hidden_command(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// Parse PCM sample rate from a Gemini `inlineData.mimeType` string
/// (e.g. `"audio/L16;codec=pcm;rate=24000"`), falling back to `24_000`.
pub fn parse_pcm_sample_rate_from_mime(mime: &str) -> u32 {
    for part in mime.split(';') {
        let trimmed = part.trim();
        if let Some(rest) = trimmed
            .strip_prefix("rate=")
            .or_else(|| trimmed.strip_prefix("RATE="))
        {
            if let Ok(rate) = rest.trim().parse::<u32>() {
                if (8_000..=192_000).contains(&rate) {
                    return rate;
                }
            }
        }
    }
    24_000
}

/// Measure exact audio duration (in seconds) from a RIFF/WAVE header + `data` chunk.
pub fn measure_wav_duration_sec(wav: &[u8]) -> Option<f64> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return None;
    }
    let mut byte_rate: u32 = 0;
    let mut data_bytes: u32 = 0;
    let mut off = 12usize;
    while off + 8 <= wav.len() {
        let id = &wav[off..off + 4];
        let sz = u32::from_le_bytes([wav[off + 4], wav[off + 5], wav[off + 6], wav[off + 7]])
            as usize;
        let payload_start = off + 8;
        let payload_end = payload_start.saturating_add(sz).min(wav.len());
        if id == b"fmt " && payload_end >= payload_start + 16 {
            let channels = u16::from_le_bytes([wav[payload_start + 2], wav[payload_start + 3]]) as u32;
            let sample_rate = u32::from_le_bytes([
                wav[payload_start + 4],
                wav[payload_start + 5],
                wav[payload_start + 6],
                wav[payload_start + 7],
            ]);
            let parsed_br = u32::from_le_bytes([
                wav[payload_start + 8],
                wav[payload_start + 9],
                wav[payload_start + 10],
                wav[payload_start + 11],
            ]);
            let bits = u16::from_le_bytes([wav[payload_start + 14], wav[payload_start + 15]]) as u32;
            byte_rate = if parsed_br > 0 {
                parsed_br
            } else {
                sample_rate.saturating_mul(channels).saturating_mul(bits / 8)
            };
        } else if id == b"data" {
            data_bytes = (payload_end - payload_start) as u32;
            if byte_rate > 0 {
                break;
            }
        }
        let step = sz + (sz & 1);
        off = payload_start.saturating_add(step);
    }
    if byte_rate == 0 || data_bytes == 0 {
        return None;
    }
    Some(data_bytes as f64 / byte_rate as f64)
}

/// Scan a Gemini `:generateContent` JSON payload for the first `inlineData` audio part,
/// honor `mimeType` sample rate (or already-wrapped RIFF/WAVE), and return `(wav_bytes, duration_sec)`.
pub fn parse_gemini_inline_audio(val: &serde_json::Value) -> Result<(Vec<u8>, f64)> {
    let parts = val["candidates"][0]["content"]["parts"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("Gemini TTS response missing candidates[0].content.parts"))?;
    let inline = parts
        .iter()
        .find_map(|p| {
            let data = p["inlineData"]["data"].as_str()?;
            if data.trim().is_empty() {
                return None;
            }
            let mime = p["inlineData"]["mimeType"].as_str().unwrap_or("");
            Some((data, mime))
        })
        .ok_or_else(|| anyhow::anyhow!("Gemini TTS response missing inlineData audio part"))?;

    let raw = decode_base64_simple(inline.0)?;
    if raw.len() >= 44 && &raw[0..4] == b"RIFF" && &raw[8..12] == b"WAVE" {
        let dur = measure_wav_duration_sec(&raw).unwrap_or(1.0).max(0.25);
        return Ok((raw, dur));
    }
    let sample_rate = parse_pcm_sample_rate_from_mime(inline.1);
    let dur = (raw.len() as f64 / (sample_rate as f64 * 2.0)).max(0.25);
    let wav = wrap_pcm16_as_wav(&raw, sample_rate, 1);
    Ok((wav, dur))
}

/// Transcode any FFmpeg-readable audio file (e.g. ElevenLabs `mp3_44100_128`) into a normalized
/// 48 kHz stereo PCM16 `.wav` and return its exact measured duration from the WAV header.
pub fn transcode_audio_to_wav_48k(input_path: &Path, out_wav: &Path) -> Result<f64> {
    let ffmpeg = find_ffmpeg_binary()
        .ok_or_else(|| anyhow::anyhow!("bundled `ffmpeg` binary not found for audio transcode"))?;
    let mut cmd = std::process::Command::new(&ffmpeg);
    configure_hidden_command(&mut cmd);
    let out = cmd
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(input_path)
        .args(["-ar", "48000", "-ac", "2", "-c:a", "pcm_s16le"])
        .arg(out_wav)
        .output()
        .with_context(|| format!("failed to spawn {}", ffmpeg.display()))?;
    if !out.status.success() {
        anyhow::bail!(
            "ffmpeg audio transcode failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let wav_bytes = fs::read(out_wav)?;
    let dur = measure_wav_duration_sec(&wav_bytes)
        .ok_or_else(|| anyhow::anyhow!("transcoded WAV missing valid RIFF/data header"))?;
    Ok(dur.max(0.25))
}

/// Detect paid-plan / quota / billing errors on opt-in video continuity calls (e.g. ElevenLabs
/// HTTP `402 paid_plan_required` or Gemini Veo unbilled/tier errors) so callers can gracefully
/// fall back to Audio-only + `HideWebcam`.
pub fn is_paid_plan_error(status: u16, body: &str) -> bool {
    if matches!(status, 402 | 403 | 429) {
        return true;
    }
    let lower = body.to_ascii_lowercase();
    lower.contains("paid_plan_required")
        || lower.contains("insufficient_credits")
        || lower.contains("not enough credits")
        || lower.contains("billing")
        || lower.contains("quota")
        || lower.contains("subscription")
        || lower.contains("upgrade")
}

/// Select the best supported H.264/MP4 video encoder flags from `ffmpeg -encoders` output
/// so Windows LGPL builds (`libopenh264`), macOS (`h264_videotoolbox`), and Linux system builds
/// (`libx264` / `mpeg4`) all succeed without hardcoding an absent encoder.
fn select_h264_encoder_args_from_list(
    encoders_output: &str,
    is_macos: bool,
) -> &'static [&'static str] {
    let has_encoder = |name: &str| -> bool {
        encoders_output.lines().any(|line| {
            let mut parts = line.split_whitespace();
            matches!(
                (parts.next(), parts.next()),
                (Some(flags), Some(enc))
                    if flags.len() == 6 && flags.starts_with('V') && enc == name
            )
        })
    };

    if is_macos {
        if has_encoder("h264_videotoolbox") {
            return &["-c:v", "h264_videotoolbox", "-allow_sw", "1"];
        }
        if has_encoder("libopenh264") {
            return &["-c:v", "libopenh264"];
        }
        if has_encoder("libx264") {
            return &["-c:v", "libx264", "-preset", "veryfast", "-crf", "20"];
        }
    } else {
        if has_encoder("libopenh264") {
            return &["-c:v", "libopenh264"];
        }
        if has_encoder("libx264") {
            return &["-c:v", "libx264", "-preset", "veryfast", "-crf", "20"];
        }
        if has_encoder("h264_mf") {
            return &["-c:v", "h264_mf"];
        }
    }
    &["-c:v", "mpeg4", "-q:v", "3"]
}

pub(crate) fn select_h264_encoder_args(ffmpeg: &Path) -> &'static [&'static str] {
    let mut cmd = std::process::Command::new(ffmpeg);
    configure_hidden_command(&mut cmd);
    if let Ok(out) = cmd.args(["-hide_banner", "-encoders"]).output() {
        if out.status.success() {
            let list = String::from_utf8_lossy(&out.stdout);
            return select_h264_encoder_args_from_list(&list, cfg!(target_os = "macos"));
        }
    }
    if cfg!(target_os = "macos") {
        &["-c:v", "h264_videotoolbox", "-allow_sw", "1"]
    } else {
        &["-c:v", "libopenh264"]
    }
}

/// Scrub-friendly H.264 encoder flags (`-g 12`, zero B-frames where supported) so AI avatar,
/// lip-sync, and static freeze-hold clips seek and scrub smoothly at 60 fps in the native
/// compositor instead of defaulting to infinite GOP (`libopenh264` `g=-1` / `keyframes=1`).
fn select_scrub_h264_encoder_args_from_base(base: &[&'static str]) -> Vec<&'static str> {
    let enc = base.get(1).copied().unwrap_or("");
    match enc {
        "libx264" => vec![
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "18",
            "-g",
            "12",
            "-keyint_min",
            "12",
            "-bf",
            "0",
            "-sc_threshold",
            "0",
        ],
        "h264_videotoolbox" => vec![
            "-c:v",
            "h264_videotoolbox",
            "-allow_sw",
            "1",
            "-g",
            "12",
            "-bf",
            "0",
        ],
        "libopenh264" => vec!["-c:v", "libopenh264", "-g", "12", "-b:v", "6M"],
        "h264_mf" => vec!["-c:v", "h264_mf", "-g", "12"],
        _ => {
            let mut v = base.to_vec();
            v.extend_from_slice(&["-g", "12", "-bf", "0"]);
            v
        }
    }
}

#[cfg(test)]
fn select_scrub_h264_encoder_args_from_list(
    encoders_output: &str,
    is_macos: bool,
) -> Vec<&'static str> {
    let base = select_h264_encoder_args_from_list(encoders_output, is_macos);
    select_scrub_h264_encoder_args_from_base(base)
}

pub(crate) fn select_scrub_h264_encoder_args(ffmpeg: &Path) -> Vec<&'static str> {
    select_scrub_h264_encoder_args_from_base(select_h264_encoder_args(ffmpeg))
}

/// Build an LGPL-compliant freeze-frame `.mp4` clip (`ext:synth_N.mp4`) holding the cut frame of
/// `host_video_path` at `cut_source_sec` for `duration_sec`, muxed with `audio_wav_path` (or
/// video-only when `audio_wav_path` is `None` for `SubtitleOnly` mode).
#[allow(clippy::too_many_arguments)]
pub fn build_freeze_frame_extension_clip(
    host_video_path: Option<&Path>,
    cut_source_sec: f64,
    audio_wav_path: Option<&Path>,
    duration_sec: f64,
    width: u32,
    height: u32,
    fps: f64,
    out_mp4_path: &Path,
) -> Result<()> {
    build_freeze_frame_from_window(
        host_video_path, (cut_source_sec - 0.25).max(0.)..=cut_source_sec,
        audio_wav_path, duration_sec, width, height, fps, out_mp4_path,
    )
}

/// Decode from the start of the window and hold the image at its end. At
/// video EOF the last real picture can precede the requested PTS by more
/// than one nominal frame, particularly in VFR and audio-tailed recordings.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_freeze_frame_from_window(
    host_video_path: Option<&Path>,
    window: std::ops::RangeInclusive<f64>,
    audio_wav_path: Option<&Path>,
    duration_sec: f64,
    width: u32,
    height: u32,
    fps: f64,
    out_mp4_path: &Path,
) -> Result<()> {
    let from = window.start().max(0.);
    let offset = (*window.end() - from).max(0.);
    let ffmpeg = find_ffmpeg_binary()
        .ok_or_else(|| anyhow::anyhow!("bundled `ffmpeg` binary not found to build speech clip"))?;
    if let Some(parent) = out_mp4_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let w = (width.max(320) / 2) * 2;
    let h = (height.max(180) / 2) * 2;
    let eff_fps = fps.clamp(15.0, 60.0);
    let dur = duration_sec.max(0.25);
    let dur_str = format!("{dur:.3}");
    let fps_str = format!("{eff_fps:.3}");

    let mut cmd = std::process::Command::new(&ffmpeg);
    configure_hidden_command(&mut cmd);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error"]);

    let has_host = host_video_path.is_some_and(Path::is_file);
    if let Some(host) = host_video_path.filter(|p| p.is_file()) {
        cmd.args(["-ss", &format!("{from:.6}"), "-i"])
            .arg(host);
    } else {
        cmd.args([
            "-f",
            "lavfi",
            "-i",
            &format!("color=c=0x111318:s={w}x{h}:r={fps_str}:d={dur_str}"),
        ]);
    }
    if let Some(wav) = audio_wav_path.filter(|p| p.is_file()) {
        cmd.arg("-i").arg(wav);
    }

    if has_host {
        // Extend before selecting the cut so a trailing audio-only interval
        // still yields the final picture. Extend the selected frame before
        // fps too: fps can discard a single 16 ms input frame at 30 Hz.
        let tail = offset + 1.;
        let pad = dur + 1.;
        let vf = format!(
            "[0:v]tpad=stop_mode=clone:stop_duration={tail:.6},trim=start={offset:.6},trim=start_frame=0:end_frame=1,setpts=PTS-STARTPTS,scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,tpad=stop_mode=clone:stop_duration={pad:.6},fps={fps_str},format=yuv420p[v]"
        );
        cmd.args(["-filter_complex", &vf, "-map", "[v]"]);
    } else {
        cmd.args(["-map", "0:v"]);
    }
    if audio_wav_path.is_some_and(Path::is_file) {
        cmd.args(["-map", "1:a"]);
    }

    cmd.args(select_scrub_h264_encoder_args(&ffmpeg));
    cmd.args(["-pix_fmt", "yuv420p"]);
    if audio_wav_path.is_some_and(Path::is_file) {
        cmd.args(["-c:a", "aac", "-ar", "48000", "-ac", "2", "-b:a", "192k"]);
    } else {
        cmd.arg("-an");
    }
    cmd.args(["-movflags", "+faststart", "-t", &dur_str])
        .arg(out_mp4_path);

    let out = cmd
        .output()
        .with_context(|| format!("failed to invoke {}", ffmpeg.display()))?;
    if !out.status.success() {
        anyhow::bail!(
            "ffmpeg freeze-frame clip build failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub enum ContinuityVideoOutcome {
    Ready {
        webcam_mp4_path: PathBuf,
        summary: String,
    },
    FallbackToHideWebcam {
        reason: String,
    },
}

fn extract_video_frame_jpg(
    ffmpeg: &Path,
    video_path: &Path,
    at_sec: f64,
    out_jpg: &Path,
) -> Result<()> {
    let mut cmd = std::process::Command::new(ffmpeg);
    configure_hidden_command(&mut cmd);
    let out = cmd
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            &format!("{:.3}", at_sec.max(0.0)),
            "-i",
        ])
        .arg(video_path)
        .args(["-frames:v", "1", "-q:v", "3"])
        .arg(out_jpg)
        .output()?;
    if !out.status.success() || !out_jpg.is_file() {
        anyhow::bail!(
            "failed to extract webcam JPEG frame at {:.2}s: {}",
            at_sec,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Build the exact OpenAPI 3.1.0 request body for ElevenLabs `POST /v1/flows/video`
/// (`creatify-aurora-2` + `inline_base64` JPEG & WAV — zero orphan `/v1/assets` uploads).
pub fn build_elevenlabs_aurora2_request(
    model_id: &str,
    jpeg_bytes: &[u8],
    wav_bytes: &[u8],
) -> serde_json::Value {
    serde_json::json!({
        "model_id": model_id,
        "image": {
            "type": "inline_base64",
            "content_base64": encode_base64_simple(jpeg_bytes),
            "mime_type": "image/jpeg"
        },
        "audio": {
            "type": "inline_base64",
            "content_base64": encode_base64_simple(wav_bytes),
            "mime_type": "audio/wav"
        },
        "resolution": "720p"
    })
}

fn extract_video_frame_png(
    ffmpeg: &Path,
    video_path: &Path,
    at_sec: f64,
    out_png: &Path,
) -> Result<()> {
    let mut cmd = std::process::Command::new(ffmpeg);
    configure_hidden_command(&mut cmd);
    let out = cmd
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            &format!("{:.3}", at_sec.max(0.0)),
            "-i",
        ])
        .arg(video_path)
        .args(["-frames:v", "1"])
        .arg(out_png)
        .output()?;
    if !out.status.success() || !out_png.is_file() {
        anyhow::bail!(
            "failed to extract webcam frame at {:.2}s: {}",
            at_sec,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn conform_continuity_webcam_clip(
    ffmpeg: &Path,
    raw_video: &Path,
    end_frame_png: Option<&Path>,
    duration_sec: f64,
    cam_w: u32,
    cam_h: u32,
    fps: f64,
    out_mp4: &Path,
) -> Result<()> {
    let w = (cam_w.max(320) / 2) * 2;
    let h = (cam_h.max(240) / 2) * 2;
    let dur = duration_sec.max(0.35);
    let fps_str = format!("{:.3}", fps.clamp(15.0, 60.0));
    let dur_str = format!("{dur:.3}");

    let mut cmd = std::process::Command::new(ffmpeg);
    configure_hidden_command(&mut cmd);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(raw_video);

    if let Some(end_png) = end_frame_png.filter(|p| p.is_file() && dur > 0.40) {
        let fade_dur = 0.15_f64;
        let offset = (dur - fade_dur).max(0.1);
        cmd.args(["-loop", "1", "-t", &format!("{fade_dur:.3}"), "-i"])
            .arg(end_png);
        let vf = format!(
            "[0:v]scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},fps={fps_str},tpad=stop_mode=clone:stop_duration={dur_str},trim=0:{dur_str},setpts=PTS-STARTPTS,format=yuv420p[v0];\
             [1:v]scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},fps={fps_str},format=yuv420p[v1];\
             [v0][v1]xfade=transition=fade:duration={fade_dur:.3}:offset={offset:.3},format=yuv420p[v]"
        );
        cmd.args(["-filter_complex", &vf, "-map", "[v]"]);
    } else {
        let vf = format!(
            "scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},fps={fps_str},tpad=stop_mode=clone:stop_duration={dur_str},format=yuv420p"
        );
        cmd.args(["-vf", &vf]);
    }

    cmd.args(select_scrub_h264_encoder_args(ffmpeg));
    cmd.args(["-pix_fmt", "yuv420p", "-an", "-movflags", "+faststart", "-t", &dur_str])
        .arg(out_mp4);

    let out = cmd.output()?;
    if !out.status.success() {
        anyhow::bail!(
            "ffmpeg continuity webcam conform failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

fn sleep_cancellable(cancel: &std::sync::atomic::AtomicBool, total: std::time::Duration) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < total {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    cancel.load(std::sync::atomic::Ordering::Relaxed)
}

/// Opt-in 2nd-step single-key zero-shot webcam continuity generator (`AnimatePip`):
/// - `fal`: Sync Lipsync v2 / v2 Pro / 1.9 on real webcam segment, or OmniHuman v1.5 / Creatify Aurora photo avatar
/// - `gemini`: Veo 3.1 `start_frame` + `end_frame` interpolation (`veo-3.1-generate-preview:predictLongRunning`)
/// - `elevenlabs`: `creatify-aurora` zero-shot portrait lip-sync (`/v1/flows/video`, catching `402 paid_plan_required`)
#[allow(clippy::too_many_arguments)]
pub fn generate_webcam_continuity_clip_with_model(
    config_dir: &Path,
    provider_id: &str,
    api_key: &str,
    spoken_text: &str,
    host_webcam_path: &Path,
    cut_source_sec: f64,
    audio_wav_path: Option<&Path>,
    duration_sec: f64,
    cam_w: u32,
    cam_h: u32,
    fps: f64,
    video_model: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<ContinuityVideoOutcome> {
    generate_webcam_continuity_clip_with_options(
        config_dir,
        provider_id,
        api_key,
        spoken_text,
        host_webcam_path,
        cut_source_sec,
        audio_wav_path,
        duration_sec,
        cam_w,
        cam_h,
        fps,
        video_model,
        None,
        None,
        cancel,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn generate_webcam_continuity_clip_with_options(
    config_dir: &Path,
    provider_id: &str,
    api_key: &str,
    spoken_text: &str,
    host_webcam_path: &Path,
    cut_source_sec: f64,
    audio_wav_path: Option<&Path>,
    duration_sec: f64,
    cam_w: u32,
    cam_h: u32,
    fps: f64,
    video_model: Option<&str>,
    video_resolution: Option<&str>,
    lipsync_mode: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<ContinuityVideoOutcome> {
    generate_webcam_continuity_clip_with_progress(
        config_dir,
        provider_id,
        api_key,
        spoken_text,
        host_webcam_path,
        cut_source_sec,
        audio_wav_path,
        duration_sec,
        cam_w,
        cam_h,
        fps,
        video_model,
        video_resolution,
        lipsync_mode,
        cancel,
        WebcamReference::Insertion,
        &mut |_| {},
    )
}

/// A filmed passage already has its own motion. An insertion uses a
/// neighbouring sample. Both are assembled by Transcript after lip-sync.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WebcamReference {
    Insertion,
    FilmedPassage,
    Presenter,
}

impl WebcamReference {
    /// A filmed passage is sent whole: it must end on the picture that follows it.
    fn sample_length(self, duration: f64) -> f64 {
        if self == Self::FilmedPassage { duration.max(2.5) } else { lipsync_segment_duration(duration) }
    }

    fn sample_end(self, at: f64, duration: f64) -> f64 {
        // The extractor takes a window ending at its input position.
        if self == Self::FilmedPassage {
            at + self.sample_length(duration)
        } else {
            at
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn generate_webcam_continuity_clip_with_progress(
    config_dir: &Path,
    provider_id: &str,
    api_key: &str,
    spoken_text: &str,
    host_webcam_path: &Path,
    cut_source_sec: f64,
    audio_wav_path: Option<&Path>,
    duration_sec: f64,
    cam_w: u32,
    cam_h: u32,
    fps: f64,
    video_model: Option<&str>,
    video_resolution: Option<&str>,
    lipsync_mode: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
    reference: WebcamReference,
    on_progress: &mut dyn FnMut(FalProgress),
) -> Result<ContinuityVideoOutcome> {
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    if !is_tts_provider_enabled(provider_id) {
        return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
            reason: format!(
                "Provider `{provider_id}` is temporarily disabled; use `{DEFAULT_TTS_PROVIDER_ID}` — kept audio with webcam hidden"
            ),
        });
    }
    if api_key.trim().is_empty() {
        return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
            reason: format!("No API key configured for `{provider_id}` — kept audio with webcam hidden"),
        });
    }
    let Some(ffmpeg) = find_ffmpeg_binary() else {
        return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
            reason: "Bundled ffmpeg not available for webcam continuity — kept audio with webcam hidden".into(),
        });
    };
    if !host_webcam_path.is_file() {
        return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
            reason: "Host clip has no webcam recording file — kept audio with webcam hidden".into(),
        });
    }

    let out_dir = config_dir.join("tts_cache");
    fs::create_dir_all(&out_dir)?;
    let job_id = openscreen_core::store::next_unique_id("cam_bridge");
    let start_png = out_dir.join(format!("{job_id}_start.png"));
    let end_png = out_dir.join(format!("{job_id}_end.png"));
    // fal.ai receives a video or its own JPEG. Only a legacy bridge ends on a still.
    let (start_bytes, end_bytes) = if provider_id == "fal" {
        if reference == WebcamReference::Insertion {
            let _ = extract_video_frame_png(&ffmpeg, host_webcam_path, cut_source_sec + 0.04, &end_png);
        }
        (Vec::new(), Vec::new())
    } else {
        extract_video_frame_png(&ffmpeg, host_webcam_path, (cut_source_sec - 0.04).max(0.0), &start_png)?;
        let _ = extract_video_frame_png(&ffmpeg, host_webcam_path, cut_source_sec + 0.04, &end_png);
        let start = fs::read(&start_png)?;
        let end = fs::read(&end_png).unwrap_or_else(|_| start.clone());
        (start, end)
    };

    let raw_mp4 = out_dir.join(format!("{job_id}_raw.mp4"));
    let final_mp4 = out_dir.join(format!("{job_id}.mp4"));
    let req_timeout = Duration::from_secs(120);

    match provider_id {
        "fal" => {
            let Some(wav_path) = audio_wav_path.filter(|p| p.is_file()) else {
                let _ = fs::remove_file(&start_png);
                let _ = fs::remove_file(&end_png);
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: "fal.ai PiP lip-sync requires generated voice audio — kept webcam hidden".into(),
                });
            };
            let chosen_model = video_model
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_FAL_VIDEO_MODEL_ID);
            let (endpoint, is_real_webcam) = fal_video_model_endpoint(chosen_model);
            let audio_bytes = fs::read(wav_path)?;
            on_progress(FalProgress::Uploading);
            let audio_url = match fal_upload_bytes(api_key, "speech.wav", "audio/wav", &audio_bytes) {
                Ok(u) => u,
                Err(err) => {
                    let _ = fs::remove_file(&start_png);
                    let _ = fs::remove_file(&end_png);
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: format!("{err:#} — kept audio with webcam hidden."),
                    });
                }
            };

            let payload = if is_real_webcam {
                let seg_mp4 = out_dir.join(format!("{job_id}_webcam_seg.mp4"));
                let max_h = fal_video_resolution_max_height(
                    video_resolution.unwrap_or(DEFAULT_FAL_VIDEO_RESOLUTION),
                );
                if let Err(err) = extract_webcam_segment_mp4_with_resolution(
                    &ffmpeg,
                    host_webcam_path,
                    reference.sample_end(cut_source_sec, duration_sec),
                    reference.sample_length(duration_sec),
                    max_h,
                    &seg_mp4,
                ) {
                    let _ = fs::remove_file(&seg_mp4);
                    let _ = fs::remove_file(&start_png);
                    let _ = fs::remove_file(&end_png);
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: format!("Webcam segment extract failed ({err:#}) — kept audio with webcam hidden."),
                    });
                }
                let seg_bytes = fs::read(&seg_mp4)?;
                let _ = fs::remove_file(&seg_mp4);
                let video_url = match fal_upload_bytes(api_key, "webcam_segment.mp4", "video/mp4", &seg_bytes) {
                    Ok(u) => u,
                    Err(err) => {
                        let _ = fs::remove_file(&start_png);
                        let _ = fs::remove_file(&end_png);
                        return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                            reason: format!("{err:#} — kept audio with webcam hidden."),
                        });
                    }
                };
                build_fal_lipsync_video_payload(
                    &video_url,
                    &audio_url,
                    lipsync_mode.unwrap_or(DEFAULT_FAL_LIPSYNC_MODE),
                )
            } else {
                let start_jpg = out_dir.join(format!("{job_id}_start.jpg"));
                if let Err(err) = extract_video_frame_jpg(
                    &ffmpeg,
                    host_webcam_path,
                    (cut_source_sec - 0.04).max(0.0),
                    &start_jpg,
                ) {
                    let _ = fs::remove_file(&start_jpg);
                    let _ = fs::remove_file(&start_png);
                    let _ = fs::remove_file(&end_png);
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: format!("Webcam frame extract failed ({err:#}) — kept audio with webcam hidden."),
                    });
                }
                let jpg_bytes = fs::read(&start_jpg)?;
                let _ = fs::remove_file(&start_jpg);
                let image_url = match fal_upload_bytes(api_key, "start.jpg", "image/jpeg", &jpg_bytes) {
                    Ok(u) => u,
                    Err(err) => {
                        let _ = fs::remove_file(&start_png);
                        let _ = fs::remove_file(&end_png);
                        return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                            reason: format!("{err:#} — kept audio with webcam hidden."),
                        });
                    }
                };
                build_fal_avatar_video_payload(
                    &image_url,
                    &audio_url,
                    video_resolution.unwrap_or(DEFAULT_FAL_VIDEO_RESOLUTION),
                )
            };

            let run_res = fal_queue_run_with_progress(api_key, endpoint, &payload, cancel, on_progress);
            let val = match run_res {
                Ok(v) => v,
                Err(err) => {
                    let _ = fs::remove_file(&start_png);
                    let _ = fs::remove_file(&end_png);
                    if cancel.load(Ordering::Relaxed) {
                        return Err(err);
                    }
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: format!("{err:#} — kept audio with webcam hidden."),
                    });
                }
            };
            let Some(out_url) = val["video"]["url"]
                .as_str()
                .or_else(|| val["video_url"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                let _ = fs::remove_file(&start_png);
                let _ = fs::remove_file(&end_png);
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: "fal.ai PiP video response missing video.url — kept audio with webcam hidden.".into(),
                });
            };
            on_progress(FalProgress::Downloading);
            let (dl_st, dl_bytes) =
                http_request_bytes("GET", out_url, &[], None, Duration::from_secs(120))?;
            if !(200..300).contains(&dl_st) || dl_bytes.is_empty() {
                let _ = fs::remove_file(&start_png);
                let _ = fs::remove_file(&end_png);
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: format!(
                        "{} — kept audio with webcam hidden.",
                        format_fal_http_error("fal.ai video download", dl_st, &dl_bytes)
                    ),
                });
            }
            fs::write(&raw_mp4, &dl_bytes)?;
            on_progress(FalProgress::Converting);
            conform_continuity_webcam_clip(
                &ffmpeg,
                &raw_mp4,
                // Only a legacy bridge returns to a frozen cut frame. Forcing
                // this on every cue jumps back to its first pose before the
                // compositor performs its own transition.
                (reference == WebcamReference::Insertion).then_some(end_png.as_path()),
                duration_sec,
                cam_w,
                cam_h,
                fps,
                &final_mp4,
            )?;
            let _ = fs::remove_file(&raw_mp4);
            let _ = fs::remove_file(&start_png);
            let _ = fs::remove_file(&end_png);
            Ok(ContinuityVideoOutcome::Ready {
                webcam_mp4_path: final_mp4,
                summary: format!(
                    "fal.ai {} webcam lip-sync ready",
                    fal_video_model_label(chosen_model)
                ),
            })
        }
        "gemini" => {
            let veo_dur = if duration_sec <= 4.0 {
                4
            } else if duration_sec <= 6.0 {
                6
            } else {
                8
            };
            let aspect = if cam_h > cam_w { "9:16" } else { "16:9" };
            let prompt = format!(
                "Natural subtle talking-head webcam shot of the same person speaking calmly to camera in the exact same room and lighting, smoothly connecting the first frame to the last frame while speaking: \"{}\"",
                spoken_text.trim()
            );
            let body = serde_json::json!({
                "instances": [{
                    "prompt": prompt,
                    "image": {
                        "bytesBase64Encoded": encode_base64_simple(&start_bytes),
                        "mimeType": "image/png"
                    },
                    "lastFrame": {
                        "bytesBase64Encoded": encode_base64_simple(&end_bytes),
                        "mimeType": "image/png"
                    }
                }],
                "parameters": {
                    "aspectRatio": aspect,
                    "resolution": "720p",
                    "durationSeconds": veo_dur,
                    "sampleCount": 1
                }
            });
            let body_bytes = serde_json::to_vec(&body)?;
            let (status, resp) = http_request_bytes(
                "POST",
                "https://generativelanguage.googleapis.com/v1beta/models/veo-3.1-generate-preview:predictLongRunning",
                &[
                    ("x-goog-api-key", api_key),
                    ("Content-Type", "application/json"),
                ],
                Some(&body_bytes),
                req_timeout,
            )?;
            let resp_text = String::from_utf8_lossy(&resp);
            if !(200..300).contains(&status) {
                let reason = if is_paid_plan_error(status, &resp_text) {
                    format!("Gemini Veo 3.1 requires billed video access (HTTP {status}) — kept Gemini audio with webcam hidden")
                } else {
                    format!("Gemini Veo 3.1 failed (HTTP {status}) — kept Gemini audio with webcam hidden")
                };
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam { reason });
            }
            let val: serde_json::Value = serde_json::from_slice(&resp)?;
            let Some(op_name) = val["name"].as_str().filter(|s| !s.is_empty()) else {
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: "Gemini Veo response missing operation name — kept audio with webcam hidden".into(),
                });
            };
            let poll_url = format!(
                "https://generativelanguage.googleapis.com/v1beta/{}",
                op_name.trim_start_matches('/')
            );
            let deadline = std::time::Instant::now() + Duration::from_secs(900);
            let video_uri = loop {
                if sleep_cancellable(cancel, Duration::from_secs(3)) {
                    anyhow::bail!("Webcam continuity generation cancelled");
                }
                if std::time::Instant::now() > deadline {
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: "Gemini Veo timed out — kept audio with webcam hidden".into(),
                    });
                }
                let (pst, presp) = http_request_bytes(
                    "GET",
                    &poll_url,
                    &[("x-goog-api-key", api_key)],
                    None,
                    Duration::from_secs(30),
                )?;
                if !(200..300).contains(&pst) {
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: format!("Gemini Veo poll HTTP {pst} — kept audio with webcam hidden"),
                    });
                }
                let pv: serde_json::Value = serde_json::from_slice(&presp)?;
                if pv["done"].as_bool().unwrap_or(false) {
                    if let Some(err) = pv.get("error").filter(|e| !e.is_null()) {
                        let msg = err["message"].as_str().unwrap_or("generation refused");
                        return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                            reason: format!("Gemini Veo declined ({msg}) — kept audio with webcam hidden"),
                        });
                    }
                    if let Some(uri) = pv["response"]["generateVideoResponse"]["generatedSamples"][0]
                        ["video"]["uri"]
                        .as_str()
                    {
                        break uri.to_owned();
                    }
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: "Gemini Veo completed without video URI — kept audio with webcam hidden".into(),
                    });
                }
            };
            let (dl_st, dl_bytes) = http_request_bytes(
                "GET",
                &video_uri,
                &[("x-goog-api-key", api_key)],
                None,
                Duration::from_secs(120),
            )?;
            if !(200..300).contains(&dl_st) || dl_bytes.is_empty() {
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: format!("Gemini Veo download failed (HTTP {dl_st}) — kept audio with webcam hidden"),
                });
            }
            fs::write(&raw_mp4, &dl_bytes)?;
            conform_continuity_webcam_clip(&ffmpeg, &raw_mp4, None, duration_sec, cam_w, cam_h, fps, &final_mp4)?;
            let _ = fs::remove_file(&raw_mp4);
            let _ = fs::remove_file(&start_png);
            let _ = fs::remove_file(&end_png);
            Ok(ContinuityVideoOutcome::Ready {
                webcam_mp4_path: final_mp4,
                summary: "Gemini Veo 3.1 PiP webcam continuity ready".into(),
            })
        }
        "elevenlabs" => {
            let Some(wav_path) = audio_wav_path.filter(|p| p.is_file()) else {
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: "ElevenLabs lip-sync requires generated voice audio — kept webcam hidden".into(),
                });
            };
            let start_jpg = out_dir.join(format!("{job_id}_start.jpg"));
            extract_video_frame_jpg(
                &ffmpeg,
                host_webcam_path,
                (cut_source_sec - 0.04).max(0.0),
                &start_jpg,
            )?;
            let jpeg_bytes = fs::read(&start_jpg)?;
            let audio_bytes = fs::read(wav_path)?;

            // Exact ElevenLabs OpenAPI 3.1.0 `POST /v1/flows/video` (`creatify-aurora-2` + `inline_base64`,
            // zero orphan workspace assets). Falls back to `creatify-aurora` only if model_id is rejected.
            let mut used_model = "creatify-aurora-2";
            let flow_body = build_elevenlabs_aurora2_request(used_model, &jpeg_bytes, &audio_bytes);
            let flow_bytes = serde_json::to_vec(&flow_body)?;
            let (mut st3, mut r3) = http_request_bytes(
                "POST",
                "https://api.elevenlabs.io/v1/flows/video",
                &[
                    ("xi-api-key", api_key),
                    ("Content-Type", "application/json"),
                    ("Accept", "application/json"),
                ],
                Some(&flow_bytes),
                req_timeout,
            )?;
            let mut r3_str = String::from_utf8_lossy(&r3).into_owned();
            if matches!(st3, 400 | 404 | 422)
                && r3_str.to_ascii_lowercase().contains("model")
            {
                used_model = "creatify-aurora";
                let fb_body =
                    build_elevenlabs_aurora2_request(used_model, &jpeg_bytes, &audio_bytes);
                let fb_bytes = serde_json::to_vec(&fb_body)?;
                let (st_fb, r_fb) = http_request_bytes(
                    "POST",
                    "https://api.elevenlabs.io/v1/flows/video",
                    &[
                        ("xi-api-key", api_key),
                        ("Content-Type", "application/json"),
                        ("Accept", "application/json"),
                    ],
                    Some(&fb_bytes),
                    req_timeout,
                )?;
                st3 = st_fb;
                r3 = r_fb;
                r3_str = String::from_utf8_lossy(&r3).into_owned();
            }
            let _ = fs::remove_file(&start_jpg);
            if !(200..300).contains(&st3) {
                let _ = fs::remove_file(&start_png);
                let _ = fs::remove_file(&end_png);
                let _ = &r3_str;
                let reason = format!(
                    "{} — kept audio with webcam hidden.",
                    format_elevenlabs_http_error("Webcam avatar", st3, &r3)
                );
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam { reason });
            }
            let v3: serde_json::Value = serde_json::from_slice(&r3)?;
            let Some(gen_id) = v3["generation_id"]
                .as_str()
                .or_else(|| v3["id"].as_str())
                .or_else(|| v3["flow_id"].as_str())
            else {
                let _ = fs::remove_file(&start_png);
                let _ = fs::remove_file(&end_png);
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: "ElevenLabs video flow missing generation id — kept audio with webcam hidden".into(),
                });
            };
            let poll_url = format!("https://api.elevenlabs.io/v1/flows/video/{gen_id}");
            let deadline = std::time::Instant::now() + Duration::from_secs(900);
            let out_url = loop {
                if sleep_cancellable(cancel, Duration::from_secs(3)) {
                    let _ = fs::remove_file(&start_png);
                    let _ = fs::remove_file(&end_png);
                    anyhow::bail!("Webcam continuity generation cancelled");
                }
                if std::time::Instant::now() > deadline {
                    let _ = fs::remove_file(&start_png);
                    let _ = fs::remove_file(&end_png);
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: "ElevenLabs video continuity timed out — kept audio with webcam hidden".into(),
                    });
                }
                let (pst, presp) = http_request_bytes(
                    "GET",
                    &poll_url,
                    &[("xi-api-key", api_key), ("Accept", "application/json")],
                    None,
                    Duration::from_secs(30),
                )?;
                if !(200..300).contains(&pst) {
                    let _ = fs::remove_file(&start_png);
                    let _ = fs::remove_file(&end_png);
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: format!(
                            "{} — kept audio with webcam hidden.",
                            format_elevenlabs_http_error("Webcam avatar poll", pst, &presp)
                        ),
                    });
                }
                let pv: serde_json::Value = serde_json::from_slice(&presp)?;
                let status_str = pv["status"].as_str().unwrap_or("");
                if status_str.eq_ignore_ascii_case("completed") {
                    if let Some(u) = pv["content_url"]
                        .as_str()
                        .or_else(|| pv["video_url"].as_str())
                        .or_else(|| pv["output"]["url"].as_str())
                    {
                        break u.to_owned();
                    }
                    let _ = fs::remove_file(&start_png);
                    let _ = fs::remove_file(&end_png);
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: "ElevenLabs video flow missing content_url — kept audio with webcam hidden".into(),
                    });
                }
                if status_str.eq_ignore_ascii_case("failed") || status_str.eq_ignore_ascii_case("error") {
                    let _ = fs::remove_file(&start_png);
                    let _ = fs::remove_file(&end_png);
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: "ElevenLabs video flow failed — kept audio with webcam hidden".into(),
                    });
                }
            };
            let (dl_st, dl_bytes) = http_request_bytes("GET", &out_url, &[], None, Duration::from_secs(120))?;
            if !(200..300).contains(&dl_st) || dl_bytes.is_empty() {
                let _ = fs::remove_file(&start_png);
                let _ = fs::remove_file(&end_png);
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: format!("ElevenLabs video download HTTP {dl_st} — kept audio with webcam hidden"),
                });
            }
            fs::write(&raw_mp4, &dl_bytes)?;
            conform_continuity_webcam_clip(
                &ffmpeg,
                &raw_mp4,
                Some(&end_png),
                duration_sec,
                cam_w,
                cam_h,
                fps,
                &final_mp4,
            )?;
            let _ = fs::remove_file(&raw_mp4);
            let _ = fs::remove_file(&start_png);
            let _ = fs::remove_file(&end_png);
            Ok(ContinuityVideoOutcome::Ready {
                webcam_mp4_path: final_mp4,
                summary: format!("ElevenLabs {used_model} PiP webcam continuity ready"),
            })
        }
        "heygen" => {
            let Some(wav_path) = audio_wav_path.filter(|p| p.is_file()) else {
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: "HeyGen v3 avatar bridge requires generated voice audio — kept webcam hidden".into(),
                });
            };
            let audio_bytes = fs::read(wav_path)?;
            let boundary = format!("----OpenScreenHeyGen{}", job_id);
            let ctype_hdr = format!("multipart/form-data; boundary={boundary}");

            let img_body = build_multipart_body(&boundary, &[], "file", "start_frame.png", "image/png", &start_bytes);
            let (st1, r1) = http_request_bytes(
                "POST",
                "https://api.heygen.com/v3/assets",
                &[("x-api-key", api_key), ("Content-Type", &ctype_hdr)],
                Some(&img_body),
                req_timeout,
            )?;
            if !(200..300).contains(&st1) {
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: format!("HeyGen v3 image upload HTTP {st1} — kept audio with webcam hidden"),
                });
            }
            let v1: serde_json::Value = serde_json::from_slice(&r1)?;
            let Some(img_id) = v1["data"]["asset_id"].as_str().or_else(|| v1["asset_id"].as_str()) else {
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: "HeyGen v3 image upload missing asset_id — kept audio with webcam hidden".into(),
                });
            };

            let aud_body = build_multipart_body(&boundary, &[], "file", "speech.wav", "audio/wav", &audio_bytes);
            let (st2, r2) = http_request_bytes(
                "POST",
                "https://api.heygen.com/v3/assets",
                &[("x-api-key", api_key), ("Content-Type", &ctype_hdr)],
                Some(&aud_body),
                req_timeout,
            )?;
            if !(200..300).contains(&st2) {
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: format!("HeyGen v3 audio upload HTTP {st2} — kept audio with webcam hidden"),
                });
            }
            let v2: serde_json::Value = serde_json::from_slice(&r2)?;
            let Some(aud_id) = v2["data"]["asset_id"].as_str().or_else(|| v2["asset_id"].as_str()) else {
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: "HeyGen v3 audio upload missing asset_id — kept audio with webcam hidden".into(),
                });
            };

            let vid_req = serde_json::json!({
                "type": "image",
                "image": { "type": "asset_id", "asset_id": img_id },
                "audio_asset_id": aud_id,
                "resolution": "1080p",
                "aspect_ratio": "auto"
            });
            let vid_bytes = serde_json::to_vec(&vid_req)?;
            let (st3, r3) = http_request_bytes(
                "POST",
                "https://api.heygen.com/v3/videos",
                &[("x-api-key", api_key), ("Content-Type", "application/json")],
                Some(&vid_bytes),
                req_timeout,
            )?;
            if !(200..300).contains(&st3) {
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: format!("HeyGen v3 video submit HTTP {st3} — kept audio with webcam hidden"),
                });
            }
            let v3: serde_json::Value = serde_json::from_slice(&r3)?;
            let Some(video_id) = v3["data"]["video_id"].as_str().or_else(|| v3["video_id"].as_str()) else {
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: "HeyGen v3 submit missing video_id — kept audio with webcam hidden".into(),
                });
            };
            let poll_url = format!("https://api.heygen.com/v3/videos/{video_id}");
            let deadline = std::time::Instant::now() + Duration::from_secs(900);
            let video_url = loop {
                if sleep_cancellable(cancel, Duration::from_secs(3)) {
                    anyhow::bail!("Webcam continuity generation cancelled");
                }
                if std::time::Instant::now() > deadline {
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: "HeyGen v3 render timed out — kept audio with webcam hidden".into(),
                    });
                }
                let (pst, presp) = http_request_bytes(
                    "GET",
                    &poll_url,
                    &[("x-api-key", api_key)],
                    None,
                    Duration::from_secs(30),
                )?;
                if !(200..300).contains(&pst) {
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: format!("HeyGen v3 poll HTTP {pst} — kept audio with webcam hidden"),
                    });
                }
                let pv: serde_json::Value = serde_json::from_slice(&presp)?;
                let status_str = pv["data"]["status"]
                    .as_str()
                    .or_else(|| pv["status"].as_str())
                    .unwrap_or("");
                if status_str.eq_ignore_ascii_case("completed") {
                    if let Some(u) = pv["data"]["video_url"]
                        .as_str()
                        .or_else(|| pv["video_url"].as_str())
                    {
                        break u.to_owned();
                    }
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: "HeyGen v3 completed without video_url — kept audio with webcam hidden".into(),
                    });
                }
                if status_str.eq_ignore_ascii_case("failed") {
                    return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason: "HeyGen v3 render failed — kept audio with webcam hidden".into(),
                    });
                }
            };
            let (dl_st, dl_bytes) = http_request_bytes("GET", &video_url, &[], None, Duration::from_secs(120))?;
            if !(200..300).contains(&dl_st) || dl_bytes.is_empty() {
                return Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
                    reason: format!("HeyGen v3 download HTTP {dl_st} — kept audio with webcam hidden"),
                });
            }
            fs::write(&raw_mp4, &dl_bytes)?;
            conform_continuity_webcam_clip(
                &ffmpeg,
                &raw_mp4,
                Some(&end_png),
                duration_sec,
                cam_w,
                cam_h,
                fps,
                &final_mp4,
            )?;
            let _ = fs::remove_file(&raw_mp4);
            let _ = fs::remove_file(&start_png);
            let _ = fs::remove_file(&end_png);
            Ok(ContinuityVideoOutcome::Ready {
                webcam_mp4_path: final_mp4,
                summary: "HeyGen v3 PiP webcam continuity ready".into(),
            })
        }
        other => Ok(ContinuityVideoOutcome::FallbackToHideWebcam {
            reason: format!("Provider `{other}` does not support webcam continuity video — kept audio with webcam hidden"),
        }),
    }
}

pub fn synthesize_tts_take(
    config_dir: &Path,
    tts_id: &str,
    voice: &str,
    text: &str,
    api_key: &str,
) -> Result<TtsSynthesisResult> {
    synthesize_tts_take_with_model(config_dir, tts_id, voice, text, api_key, None)
}

pub fn synthesize_tts_take_with_model(
    config_dir: &Path,
    tts_id: &str,
    voice: &str,
    text: &str,
    api_key: &str,
    model_id_override: Option<&str>,
) -> Result<TtsSynthesisResult> {
    let never_cancel = std::sync::atomic::AtomicBool::new(false);
    synthesize_tts_take_with_options(
        config_dir,
        tts_id,
        voice,
        text,
        api_key,
        model_id_override,
        None,
        &never_cancel,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn synthesize_tts_take_with_options(
    config_dir: &Path,
    tts_id: &str,
    voice: &str,
    text: &str,
    api_key: &str,
    model_id_override: Option<&str>,
    language_hint: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<TtsSynthesisResult> {
    synthesize_tts_take_with_progress(
        config_dir,
        tts_id,
        voice,
        text,
        api_key,
        model_id_override,
        language_hint,
        cancel,
        &mut |_| {},
    )
}

#[allow(clippy::too_many_arguments)]
pub fn synthesize_tts_take_with_progress(
    config_dir: &Path,
    tts_id: &str,
    voice: &str,
    text: &str,
    api_key: &str,
    model_id_override: Option<&str>,
    language_hint: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
    on_progress: &mut dyn FnMut(FalProgress),
) -> Result<TtsSynthesisResult> {
    use anyhow::bail;
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    let out_dir = config_dir.join("tts_cache");
    fs::create_dir_all(&out_dir)?;
    let take_id = openscreen_core::store::next_unique_id("tts");
    let timeout = Duration::from_secs(90);

    if !is_tts_provider_enabled(tts_id) {
        bail!("Temporarily disabled; use {DEFAULT_TTS_PROVIDER_ID} (provider `{tts_id}` is currently gated off)");
    }

    match tts_id {
        "fal" => {
            if api_key.trim().is_empty() {
                bail!("fal.ai API key is not configured (go to AI Settings -> Voice & Lip-Sync or run scripts/set-openscreen-tts-keys.ps1)");
            }
            let model_id = model_id_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_FAL_VOICE_MODEL_ID);
            let (endpoint, payload, ext) = match model_id {
                "chatterbox-multilingual" => (
                    "fal-ai/chatterbox/text-to-speech/multilingual",
                    build_fal_chatterbox_tts_payload(text, voice, language_hint),
                    "wav",
                ),
                "qwen3-tts-1.7b" => (
                    "fal-ai/qwen-3-tts/text-to-speech/1.7b",
                    build_fal_qwen3_tts_payload(text, voice, language_hint),
                    "wav",
                ),
                "elevenlabs-v4-turbo" => (
                    "elevenlabs/tts/eleven-v4-turbo",
                    build_fal_elevenlabs_tts_payload(text),
                    "mp3",
                ),
                "elevenlabs-v4" => (
                    "elevenlabs/tts/eleven-v4",
                    build_fal_elevenlabs_tts_payload(text),
                    "mp3",
                ),
                _ => (
                    "fal-ai/minimax/speech-2.8-hd",
                    build_fal_minimax_tts_payload(text, voice),
                    "mp3",
                ),
            };
            let val = fal_queue_run_with_progress(api_key, endpoint, &payload, cancel, on_progress)?;
            let audio_url = val["audio"]["url"]
                .as_str()
                .or_else(|| val["audio_url"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow::anyhow!("fal.ai `{endpoint}` response missing audio.url"))?;
            on_progress(FalProgress::Downloading);
            let (dl_status, audio_bytes) =
                http_request_bytes("GET", audio_url, &[], None, Duration::from_secs(120))?;
            if !(200..300).contains(&dl_status) || audio_bytes.is_empty() {
                bail!(
                    "{}",
                    format_fal_http_error("fal.ai audio download", dl_status, &audio_bytes)
                );
            }
            on_progress(FalProgress::Converting);
            let tmp_raw = out_dir.join(format!("{take_id}.{ext}"));
            let out_wav = out_dir.join(format!("{take_id}.wav"));
            fs::write(&tmp_raw, &audio_bytes)?;
            if tmp_raw == out_wav {
                let tmp_in = out_dir.join(format!("{take_id}_in.wav"));
                fs::rename(&tmp_raw, &tmp_in)?;
                if let Ok(exact_dur) = transcode_audio_to_wav_48k(&tmp_in, &out_wav) {
                    let _ = fs::remove_file(&tmp_in);
                    Ok(TtsSynthesisResult {
                        file_path: out_wav,
                        duration_sec: exact_dur,
                        summary: format!(
                            "fal.ai ({}) synthesized ({exact_dur:.2}s, 48kHz WAV)",
                            fal_voice_model_label(model_id)
                        ),
                    })
                } else {
                    let dur = measure_wav_duration_sec(&audio_bytes)
                        .unwrap_or_else(|| ((text.split_whitespace().count() as f64) * 0.42).max(1.2));
                    Ok(TtsSynthesisResult {
                        file_path: tmp_in,
                        duration_sec: dur,
                        summary: format!("fal.ai synthesized ({dur:.2}s)"),
                    })
                }
            } else if let Ok(exact_dur) = transcode_audio_to_wav_48k(&tmp_raw, &out_wav) {
                let _ = fs::remove_file(&tmp_raw);
                Ok(TtsSynthesisResult {
                    file_path: out_wav,
                    duration_sec: exact_dur,
                    summary: format!(
                        "fal.ai ({}) synthesized ({exact_dur:.2}s, 48kHz WAV)",
                        fal_voice_model_label(model_id)
                    ),
                })
            } else {
                let fallback_dur = ((text.split_whitespace().count() as f64) * 0.42).max(1.2);
                Ok(TtsSynthesisResult {
                    file_path: tmp_raw,
                    duration_sec: fallback_dur,
                    summary: format!("fal.ai synthesized ({} KB)", audio_bytes.len() / 1024),
                })
            }
        }
        "elevenlabs" => {
            if api_key.trim().is_empty() {
                bail!("ElevenLabs API key is not configured (go to AI Settings → Voice & TTS or run scripts/set-openscreen-tts-keys.ps1)");
            }
            let voice_id = if voice.trim().is_empty() {
                "21m00Tcm4TlvDq8ikWAM"
            } else {
                voice.trim()
            };
            // `mp3_44100_128` works on ALL ElevenLabs tiers (Free + Paid); `pcm_24000` fails on Free.
            let url = format!(
                "https://api.elevenlabs.io/v1/text-to-speech/{voice_id}?output_format=mp3_44100_128"
            );
            let model_id = model_id_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_ELEVENLABS_TTS_MODEL_ID);
            let body = serde_json::json!({
                "text": text,
                "model_id": model_id
            });
            let body_bytes = serde_json::to_vec(&body)?;
            let (status, resp) = http_request_bytes(
                "POST",
                &url,
                &[
                    ("xi-api-key", api_key),
                    ("Content-Type", "application/json"),
                    ("Accept", "audio/mpeg"),
                ],
                Some(&body_bytes),
                timeout,
            )?;
            if !(200..300).contains(&status) {
                bail!("{}", format_elevenlabs_http_error("ElevenLabs speech", status, &resp));
            }
            let tmp_mp3 = out_dir.join(format!("{take_id}.mp3"));
            let out_wav = out_dir.join(format!("{take_id}.wav"));
            fs::write(&tmp_mp3, &resp)?;
            if let Ok(exact_dur) = transcode_audio_to_wav_48k(&tmp_mp3, &out_wav) {
                let _ = fs::remove_file(&tmp_mp3);
                Ok(TtsSynthesisResult {
                    file_path: out_wav,
                    duration_sec: exact_dur,
                    summary: format!("ElevenLabs synthesized ({exact_dur:.2}s, 48kHz WAV)"),
                })
            } else {
                let fallback_dur = ((text.split_whitespace().count() as f64) * 0.42).max(1.2);
                Ok(TtsSynthesisResult {
                    file_path: tmp_mp3,
                    duration_sec: fallback_dur,
                    summary: format!("ElevenLabs synthesized ({} KB MP3)", resp.len() / 1024),
                })
            }
        }
        "gemini" => {
            if api_key.trim().is_empty() {
                bail!("Gemini API key is not configured (go to AI Settings → Voice & TTS or run scripts/set-openscreen-tts-keys.ps1)");
            }
            let vname = if voice.trim().is_empty() {
                "Kore"
            } else {
                voice.trim()
            };
            // Send `x-goog-api-key` header instead of `?key=` query string so keys never leak in URLs/logs.
            let url = "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash-preview-tts:generateContent";
            let body = serde_json::json!({
                "contents": [{ "parts": [{ "text": text }] }],
                "generationConfig": {
                    "responseModalities": ["AUDIO"],
                    "speechConfig": {
                        "voiceConfig": {
                            "prebuiltVoiceConfig": { "voiceName": vname }
                        }
                    }
                }
            });
            let body_bytes = serde_json::to_vec(&body)?;
            let (status, resp) = http_request_bytes(
                "POST",
                url,
                &[
                    ("x-goog-api-key", api_key),
                    ("Content-Type", "application/json"),
                ],
                Some(&body_bytes),
                timeout,
            )?;
            if !(200..300).contains(&status) {
                bail!("Gemini TTS HTTP {status}: {}", String::from_utf8_lossy(&resp));
            }
            let val: serde_json::Value = serde_json::from_slice(&resp)?;
            let (wav, dur) = parse_gemini_inline_audio(&val)?;
            let out_path = out_dir.join(format!("{take_id}.wav"));
            fs::write(&out_path, &wav)?;
            Ok(TtsSynthesisResult {
                file_path: out_path,
                duration_sec: dur,
                summary: format!("Gemini TTS synthesized ({dur:.2}s)"),
            })
        }
        "heygen" => {
            if api_key.trim().is_empty() {
                bail!("HeyGen API key is not configured (go to AI Settings → Voice & TTS or run scripts/set-openscreen-tts-keys.ps1)");
            }
            let vid = if voice.trim().is_empty() || voice.trim() == "default" {
                "1bd001e7e50f421d891986aad5158bc8"
            } else {
                voice.trim()
            };
            let body = serde_json::json!({
                "voice_id": vid,
                "text": text
            });
            let body_bytes = serde_json::to_vec(&body)?;
            let (status, resp) = http_request_bytes(
                "POST",
                "https://api.heygen.com/v2/audio/tts",
                &[("X-Api-Key", api_key), ("Content-Type", "application/json")],
                Some(&body_bytes),
                timeout,
            )?;
            if !(200..300).contains(&status) {
                bail!("HeyGen HTTP {status}: {}", String::from_utf8_lossy(&resp));
            }
            let val: serde_json::Value = serde_json::from_slice(&resp)?;
            let audio_url = val["data"]["audio_url"]
                .as_str()
                .or_else(|| val["audio_url"].as_str())
                .ok_or_else(|| anyhow::anyhow!("HeyGen response missing audio_url"))?;
            let (dl_status, audio_bytes) =
                http_request_bytes("GET", audio_url, &[], None, timeout)?;
            if !(200..300).contains(&dl_status) {
                bail!("HeyGen audio download HTTP {dl_status}");
            }
            let tmp_mp3 = out_dir.join(format!("{take_id}.mp3"));
            let out_wav = out_dir.join(format!("{take_id}.wav"));
            fs::write(&tmp_mp3, &audio_bytes)?;
            if let Ok(exact_dur) = transcode_audio_to_wav_48k(&tmp_mp3, &out_wav) {
                let _ = fs::remove_file(&tmp_mp3);
                Ok(TtsSynthesisResult {
                    file_path: out_wav,
                    duration_sec: exact_dur,
                    summary: format!("HeyGen TTS synthesized ({exact_dur:.2}s, 48kHz WAV)"),
                })
            } else {
                Ok(TtsSynthesisResult {
                    file_path: tmp_mp3,
                    duration_sec: ((text.split_whitespace().count() as f64) * 0.42).max(1.2),
                    summary: format!("HeyGen TTS synthesized ({} KB)", audio_bytes.len() / 1024),
                })
            }
        }
        "piper" => {
            let Some(bin) = find_binary_candidate(&["piper.exe", "piper"]) else {
                bail!("Missing `piper` executable in PATH or app dir");
            };
            let out_path = out_dir.join(format!("{take_id}.wav"));
            let mut child = Command::new(bin)
                .args(["--model", voice.trim(), "--output_file"])
                .arg(&out_path)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(text.as_bytes())?;
            }
            let out = child.wait_with_output()?;
            if !out.status.success() {
                bail!(
                    "piper exited with {}: {}",
                    out.status,
                    String::from_utf8_lossy(&out.stderr)
                );
            }
            let dur = fs::read(&out_path)
                .ok()
                .and_then(|b| measure_wav_duration_sec(&b))
                .unwrap_or_else(|| ((text.split_whitespace().count() as f64) * 0.42).max(1.2));
            Ok(TtsSynthesisResult {
                file_path: out_path,
                duration_sec: dur,
                summary: format!("Piper local TTS synthesized ({dur:.2}s)"),
            })
        }
        "kokoro" => {
            let Some(bin) = find_binary_candidate(&[
                "kokoro-tts.exe",
                "kokoro.exe",
                "kokoro-tts",
                "kokoro",
            ]) else {
                bail!("Missing `kokoro-tts` / `kokoro` executable in PATH or app dir");
            };
            let out_path = out_dir.join(format!("{take_id}.wav"));
            let out = Command::new(bin)
                .args(["--voice", voice.trim(), "--text", text, "--output"])
                .arg(&out_path)
                .output()?;
            if !out.status.success() {
                bail!(
                    "kokoro exited with {}: {}",
                    out.status,
                    String::from_utf8_lossy(&out.stderr)
                );
            }
            let dur = fs::read(&out_path)
                .ok()
                .and_then(|b| measure_wav_duration_sec(&b))
                .unwrap_or_else(|| ((text.split_whitespace().count() as f64) * 0.42).max(1.2));
            Ok(TtsSynthesisResult {
                file_path: out_path,
                duration_sec: dur,
                summary: format!("Kokoro local TTS synthesized ({dur:.2}s)"),
            })
        }
        other => bail!("unsupported TTS provider `{other}`"),
    }
}

/// Resolve bundled public/resources asset paths (e.g. `"/wallpapers/wallpaper9.jpg"` or
/// `"mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx"`) against the executable,
/// current directory, and repository root.
pub fn resolve_bundled_asset_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return trimmed.to_string();
    }
    let direct = Path::new(trimmed);
    if direct.is_file() {
        return trimmed.to_string();
    }
    let rel = trimmed.trim_start_matches(['/', '\\']);
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.join("../Resources"));
            // Debian and AppDir install the same public tree beside usr/bin.
            #[cfg(target_os = "linux")]
            roots.push(dir.join("../share/openscreen"));
        }
        for anc in exe.ancestors() {
            roots.push(anc.to_path_buf());
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors() {
            roots.push(anc.to_path_buf());
        }
    }
    // The compile-time checkout is a developer fallback, never a portable runtime root.
    #[cfg(any(debug_assertions, test))]
    for anc in Path::new(env!("CARGO_MANIFEST_DIR")).ancestors() {
        roots.push(anc.to_path_buf());
    }
    for root in roots {
        let pub_cand = root.join("public").join(rel);
        if pub_cand.is_file() {
            return pub_cand.to_string_lossy().into_owned();
        }
        let res_cand = root.join("resources").join(rel);
        if res_cand.is_file() {
            return res_cand.to_string_lossy().into_owned();
        }
        let direct_cand = root.join(rel);
        if direct_cand.is_file() {
            return direct_cand.to_string_lossy().into_owned();
        }
    }
    trimmed.to_string()
}

/// Locate the ONNX Runtime dynamic library required by `openscreen-compositor::segmentation`.
pub fn resolve_onnx_runtime_dll() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("ORT_DYLIB_PATH") {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Some(path);
        }
    }
    let dll_name = if cfg!(windows) {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    };
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [
                dir.join(dll_name),
                dir.join("../Frameworks").join(dll_name),
                dir.join("../Resources").join(dll_name),
            ] {
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
        for anc in exe.ancestors() {
            roots.push(anc.to_path_buf());
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors() {
            roots.push(anc.to_path_buf());
        }
    }
    #[cfg(any(debug_assertions, test))]
    for anc in Path::new(env!("CARGO_MANIFEST_DIR")).ancestors() {
        roots.push(anc.to_path_buf());
    }
    let platform_dir = platform_bin_dir();
    for root in roots {
        let bin_cand = root
            .join("electron")
            .join("native")
            .join("bin")
            .join(platform_dir)
            .join(dll_name);
        if bin_cand.is_file() {
            return Some(bin_cand);
        }
    }
    if cfg!(windows) {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let installed = PathBuf::from(local_app_data)
                .join("Programs")
                .join("Openscreen")
                .join("resources")
                .join("electron")
                .join("native")
                .join("bin")
                .join("win32-x64")
                .join(dll_name);
            if installed.is_file() {
                return Some(installed);
            }
        }
    }
    None
}

/// Ensure `ORT_DYLIB_PATH` is populated before the first `ort` call (`OnceLock`).
pub fn ensure_onnx_runtime_env() -> Option<PathBuf> {
    static ORT_INIT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    ORT_INIT
        .get_or_init(|| {
            let found = resolve_onnx_runtime_dll()?;
            if std::env::var_os("ORT_DYLIB_PATH").is_none_or(|v| !Path::new(&v).is_file()) {
                std::env::set_var("ORT_DYLIB_PATH", &found);
            }
            Some(found)
        })
        .clone()
}

/// Resolve the bundled webcam segmentation ONNX model shipped under `public/mediapipe/`.
///
/// Prefers the bundled Apache-2.0 Pro model (`pp_humansegv2_lite_320x192.onnx`), falling back
/// cleanly to the legacy `selfie_segmentation_landscape.onnx` if an older staging dir is used.
pub fn resolve_selfie_segmentation_model() -> Option<PathBuf> {
    for rel in [
        "mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx",
        "mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx",
    ] {
        let resolved = resolve_bundled_asset_path(rel);
        let p = PathBuf::from(&resolved);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Whether both ONNX Runtime shared library and selfie segmentation model are present on disk.
pub fn onnx_segmentation_ready() -> bool {
    resolve_onnx_runtime_dll().is_some() && resolve_selfie_segmentation_model().is_some()
}

/// Resolved compositor cursor sprite contract matching `src/lib/cursor/cursorThemes.ts`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedCursorSprite {
    pub state: &'static str,
    pub path: String,
    pub hotspot_x: f32,
    pub hotspot_y: f32,
    pub sculpt: Option<String>,
    pub glass: Option<String>,
}

const DEFAULT_CURSOR_SPRITE_SPECS: &[(&str, &str, f32, f32)] = &[
    ("arrow", "cursors/default/arrow.png", 0.1205, 0.0881),
    ("text", "cursors/default/text.png", 0.4355, 0.5369),
    ("pointer", "cursors/default/pointer.png", 0.3874, 0.0032),
    ("crosshair", "cursors/default/crosshair.png", 0.4667, 0.4667),
    ("open-hand", "cursors/default/open-hand.png", 0.4375, 0.1724),
    ("closed-hand", "cursors/default/closed-hand.png", 0.3889, 0.4455),
    ("resize-ew", "cursors/default/resize-ew.png", 0.485, 0.4706),
    ("resize-ns", "cursors/default/resize-ns.png", 0.5, 0.5),
    ("resize-nesw", "cursors/default/resize-nesw.png", 0.5, 0.5),
    ("resize-nwse", "cursors/default/resize-nwse.png", 0.5, 0.5),
    ("move", "cursors/default/move.png", 0.4437, 0.4437),
    ("not-allowed", "cursors/default/not-allowed.png", 0.5, 0.5),
    ("wait", "cursors/default/wait.png", 0.5, 0.5),
    ("app-starting", "cursors/default/app-starting.png", 0.05, 0.0537),
    ("help", "cursors/default/help.png", 0.0515, 0.0572),
    ("up-arrow", "cursors/default/up-arrow.png", 0.5, 0.069),
];

/// Canonical bundled cursor themes matching `CURSOR_THEMES` in `cursorThemes.ts`.
pub const CURSOR_THEME_IDS: &[(&str, &str)] = &[
    ("default", "Default"),
    ("studio-ink", "Studio Ink"),
    ("prism-glow", "Prism Glow"),
    ("pop-coral", "Pop Coral"),
    ("pixel-candy", "Pixel Candy"),
    ("star-sprout", "Star Sprout"),
    ("glass-lens", "Glass Lens"),
    ("touch", "Touch"),
];

/// Resolve cursor sprites for `theme` (`default` + optional theme arrow/pointer override).
pub fn resolve_cursor_sprite_entries(theme: &str) -> Vec<ResolvedCursorSprite> {
    if theme.trim() == "touch" {
        let abs = resolve_bundled_asset_path("cursors/touch/disk.png");
        if Path::new(&abs).is_file() {
            return DEFAULT_CURSOR_SPRITE_SPECS
                .iter()
                .map(|&(state, _, _, _)| ResolvedCursorSprite {
                    state,
                    path: abs.clone(),
                    hotspot_x: 0.5,
                    hotspot_y: 0.5,
                    sculpt: None,
                    glass: None,
                })
                .collect();
        }
    }

    let mut out: Vec<ResolvedCursorSprite> = DEFAULT_CURSOR_SPRITE_SPECS
        .iter()
        .filter_map(|&(state, rel, hx, hy)| {
            let abs = resolve_bundled_asset_path(rel);
            Path::new(&abs).is_file().then_some(ResolvedCursorSprite {
                state,
                path: abs,
                hotspot_x: hx,
                hotspot_y: hy,
                sculpt: None,
                glass: None,
            })
        })
        .collect();

    let override_specs: Option<[(&str, f32, f32, bool); 2]> = match theme.trim() {
        "studio-ink" => Some([
            ("arrow", 6.2304 / 32.0, 2.0992 / 32.0, false),
            ("pointer", 12.848 / 32.0, 2.0704 / 32.0, false),
        ]),
        "prism-glow" => Some([
            ("arrow", 6.3456 / 32.0, 2.0672 / 32.0, false),
            ("pointer", 11.968 / 32.0, 2.0352 / 32.0, false),
        ]),
        "pop-coral" => Some([
            ("arrow", 10.4768 / 32.0, 2.1792 / 32.0, false),
            ("pointer", 12.3456 / 32.0, 2.0 / 32.0, false),
        ]),
        "pixel-candy" => Some([
            ("arrow", 6.5 / 32.0, 2.0 / 32.0, false),
            ("pointer", 10.75 / 32.0, 2.0 / 32.0, false),
        ]),
        "star-sprout" => Some([
            ("arrow", 4.7232 / 32.0, 2.1152 / 32.0, false),
            ("pointer", 13.1712 / 32.0, 2.0384 / 32.0, false),
        ]),
        "glass-lens" => Some([
            ("arrow", 9.744 / 32.0, 0.816 / 32.0, true),
            ("pointer", 12.872 / 32.0, 0.816 / 32.0, true),
        ]),
        _ => None,
    };

    if let Some(specs) = override_specs {
        let theme_id = theme.trim();
        for (state, hx, hy, is_glass) in specs {
            let rel = format!("cursors/{theme_id}/{state}.png");
            let abs = resolve_bundled_asset_path(&rel);
            if Path::new(&abs).is_file() {
                if let Some(slot) = out.iter_mut().find(|e| e.state == state) {
                    slot.path = abs;
                    slot.hotspot_x = hx;
                    slot.hotspot_y = hy;
                    slot.sculpt = Some(format!("{theme_id}/{state}"));
                    slot.glass = is_glass.then(|| format!("{theme_id}/{state}"));
                }
            }
        }
    }

    out
}

/// Locate an FFmpeg CLI binary (`ffmpeg-shared` / `ffmpeg`) without spawning a console window.
pub fn resolve_ffmpeg_executable() -> Option<PathBuf> {
    if let Some(found) =
        find_binary_candidate(&["ffmpeg-shared.exe", "ffmpeg.exe", "ffmpeg-shared", "ffmpeg"])
    {
        return Some(found);
    }
    if let Some(ort) = resolve_onnx_runtime_dll() {
        if let Some(dir) = ort.parent() {
            for name in ["ffmpeg-shared.exe", "ffmpeg.exe", "ffmpeg-shared", "ffmpeg"] {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    #[cfg(any(debug_assertions, test))]
    {
        let plat_dir = platform_bin_dir();
        let bin_names: &[&str] = if cfg!(windows) {
            &["ffmpeg-shared.exe", "ffmpeg.exe"]
        } else {
            &["ffmpeg-shared", "ffmpeg"]
        };
        for anc in Path::new(env!("CARGO_MANIFEST_DIR")).ancestors() {
            for name in bin_names {
                let cand = anc
                    .join("electron")
                    .join("native")
                    .join("bin")
                    .join(plat_dir)
                    .join(name);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    None
}

/// Decode one video frame at `time_sec` into PNG bytes via bundled FFmpeg (`CREATE_NO_WINDOW`).
pub fn decode_video_frame_png(
    video_path: &str,
    time_sec: f64,
    max_w: u32,
    max_h: u32,
) -> Option<Vec<u8>> {
    let resolved = resolve_bundled_asset_path(video_path);
    if !Path::new(&resolved).is_file() {
        return None;
    }
    let ffmpeg = resolve_ffmpeg_executable()?;
    let t = time_sec.max(0.0);
    let vf = format!(
        "scale='min({},iw)':'min({},ih)':force_original_aspect_ratio=decrease:in_color_matrix=bt709",
        max_w.max(32),
        max_h.max(32)
    );
    let mut cmd = std::process::Command::new(ffmpeg);
    cmd.args([
        "-hide_banner",
        "-v",
        "error",
        "-ss",
        &format!("{t:.3}"),
        "-i",
        &resolved,
        "-frames:v",
        "1",
        "-vf",
        &vf,
        "-c:v",
        "png",
        "-f",
        "image2pipe",
        "-",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd.output().ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }
    Some(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_prefs_persist_and_load_with_backward_compat() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_rec_prefs_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Backward compat: legacy settings JSON without `recordingPrefs` loads sensible defaults.
        std::fs::write(
            dir.join("recording-settings.json"),
            r#"{"llmProviderId":"openai","llmModelId":"gpt-4o"}"#,
        )
        .unwrap();
        let legacy = load_persisted_settings(&dir);
        assert!(legacy.recording_prefs.editable_cursor);
        assert!(legacy.recording_prefs.auto_zoom);
        assert_eq!(legacy.recording_prefs.camera_quality, "2160p");
        assert!(!legacy.recording_prefs.mic_enabled);

        // CHK-2: Invalid persisted camera quality values (e.g. "720p") fall back cleanly to 4K ("2160p").
        std::fs::write(
            dir.join("recording-settings.json"),
            r#"{"cameraQuality":"720p"}"#,
        )
        .unwrap();
        assert_eq!(load_persisted_settings(&dir).recording_prefs.camera_quality, "2160p");
        assert_eq!(sanitize_camera_quality("1080p"), "1080p");
        assert_eq!(sanitize_camera_quality("1440p"), "1440p");
        assert_eq!(sanitize_camera_quality("2160p"), "2160p");
        assert_eq!(sanitize_camera_quality("720p"), "2160p");
        assert_eq!(sanitize_camera_quality(""), "2160p");

        // Full RecordingPrefs roundtrip (A1-3).
        let settings = PersistedNativeSettings {
            recording_prefs: RecordingPrefs {
                system_audio: true,
                mic_enabled: true,
                camera_enabled: true,
                mic_device_id: Some("{0.0.1.00000000}.{mic-usb}".into()),
                cam_device_id: Some("@device:pnp:\\\\?\\usb#vid_046d".into()),
                camera_quality: "1440p".into(),
                editable_cursor: false,
                auto_zoom: false,
                hide_desktop_icons: true,
                keystroke_overlay_enabled: true,
                echo_cancellation: true,
                countdown_sec: 3,
                recordings_dir: Some("D:\\Captures".into()),
                ui_locale: Some("fr".into()),
                ui_theme: Some("light".into()),
            },
            ..Default::default()
        };
        save_persisted_settings(&dir, &settings).unwrap();
        let loaded = load_persisted_settings(&dir);
        assert_eq!(loaded.recording_prefs, settings.recording_prefs);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stable_update_from_rc_uses_the_canonical_repository() {
        use std::cmp::Ordering;

        let stable = parse_github_release_payload("3.0.0-rc.1", br#"{"tag_name":"v3.0.0"}"#).unwrap();
        assert!(stable.update_available);
        assert_eq!(stable.release_url, "https://github.com/getopenscreen/openscreen/releases/latest");
        assert_eq!(compare_semver("3.0.0-rc.2", "3.0.0-rc.10"), Ordering::Less);
        assert_eq!(compare_semver("3.0.0+build.2", "v3.0.0"), Ordering::Equal);
        assert_eq!(compare_semver("3.0.0", "v3.0.0-rc.1"), Ordering::Greater);
        assert_eq!(compare_semver("3.0.0-rc.1", "v2.5.0"), Ordering::Greater);
    }

    #[test]
    fn check_latest_github_release_fetches_from_local_loopback_feed() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback update feed");
        let addr = listener.local_addr().unwrap();
        let body = r#"{"tag_name":"v9.9.9","html_url":"http://127.0.0.1:8765/releases/tag/v9.9.9"}"#;
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        let url = format!("http://{addr}/latest");
        let result = check_latest_github_release("3.0.0-rc.1", Some(&url))
            .expect("loopback update check should succeed");
        let _ = handle.join();

        assert!(result.update_available);
        assert_eq!(result.current_version, "3.0.0-rc.1");
        assert_eq!(result.latest_version, "9.9.9");
        assert_eq!(
            result.release_url,
            "http://127.0.0.1:8765/releases/tag/v9.9.9"
        );
    }

    #[test]
    fn semver_comparison_and_github_release_parser_detect_updates() {
        assert_eq!(compare_semver("2.5.0", "2.5.0"), std::cmp::Ordering::Equal);
        assert_eq!(compare_semver("2.5.0", "2.6.0"), std::cmp::Ordering::Less);
        assert_eq!(compare_semver("v2.10.0", "2.9.9"), std::cmp::Ordering::Greater);
        assert_eq!(compare_semver("2.5.1-rc.1", "2.5.0"), std::cmp::Ordering::Greater);

        let newer = parse_github_release_payload(
            "2.5.0",
            br#"{"tag_name":"v2.6.0","html_url":"https://github.com/getopenscreen/openscreen/releases/tag/v2.6.0","name":"v2.6.0"}"#,
        )
        .unwrap();
        assert!(newer.update_available);
        assert_eq!(newer.latest_version, "2.6.0");
        assert!(newer.release_url.contains("/releases/tag/v2.6.0"));

        let same = parse_github_release_payload(
            "2.5.0",
            br#"{"tag_name":"v2.5.0","html_url":"https://github.com/getopenscreen/openscreen/releases/tag/v2.5.0"}"#,
        )
        .unwrap();
        assert!(!same.update_available);

        assert!(provider_supports_reasoning("openai"));
        assert!(provider_supports_reasoning("anthropic"));
        assert!(provider_supports_reasoning("google"));
        assert!(!provider_supports_reasoning("ollama"));
    }

    #[test]
    fn round13a_star_prompt_predicate_and_whisper_ggml_model_discovery() {
        // 1. Exact first-export GitHub Star predicate (`EXP-8`)
        assert!(!offers_star_prompt(0, false, false));
        assert!(offers_star_prompt(1, false, false));
        assert!(!offers_star_prompt(2, false, false));
        assert!(!offers_star_prompt(1, true, false));
        assert!(!offers_star_prompt(1, false, true));

        // 2. Persist & reload `successful_exports` + `star_prompt_dismissed`
        let dir = std::env::temp_dir().join(format!(
            "openscreen_r13a_settings_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let s = PersistedNativeSettings {
            successful_exports: 1,
            star_prompt_dismissed: true,
            ..Default::default()
        };
        save_persisted_settings(&dir, &s).unwrap();
        let loaded = load_persisted_settings(&dir);
        assert_eq!(loaded.successful_exports, 1);
        assert!(loaded.star_prompt_dismissed);

        // 3. Recursive Whisper + Silero VAD discovery inside `stt-models/whisper-ggml/` (`STT-2`, `STT-5`)
        let ggml_dir = dir.join("stt-models").join("whisper-ggml");
        std::fs::create_dir_all(&ggml_dir).unwrap();
        let w_path = ggml_dir.join("ggml-small-q8_0.bin");
        let v_path = ggml_dir.join("ggml-silero-v6.2.0.bin");
        std::fs::write(&w_path, vec![0u8; 4096]).unwrap();
        std::fs::write(&v_path, vec![0u8; 1024]).unwrap();

        let found_w = resolve_installed_whisper_model(&dir, None).expect("must find whisper model");
        assert!(found_w.ends_with("ggml-small-q8_0.bin"));
        let found_v = resolve_installed_vad_model(&dir).expect("must find silero vad model");
        assert!(found_v.ends_with("ggml-silero-v6.2.0.bin"));

        let freed = delete_stt_models(&dir).unwrap();
        assert!(freed >= 5120);
        assert!(resolve_installed_whisper_model(&dir, None).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn editor_window_bounds_persist_and_reject_corrupt_values() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_win_bounds_test_{}",
            openscreen_core::store::next_unique_id("wb")
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let valid = EditorWindowBounds {
            x: 120,
            y: 80,
            width: 1600,
            height: 920,
            maximized: true,
        };
        save_editor_window_bounds(&dir, &valid).unwrap();
        assert_eq!(load_editor_window_bounds(&dir), Some(valid));

        // Corrupt JSON, negative size, non-boolean maximized all must return None (`CHK-4`)
        std::fs::write(dir.join(EDITOR_WINDOW_FILE), b"{bad json").unwrap();
        assert_eq!(load_editor_window_bounds(&dir), None);
        std::fs::write(
            dir.join(EDITOR_WINDOW_FILE),
            r#"{"x":0,"y":0,"width":-100,"height":800,"maximized":false}"#,
        )
        .unwrap();
        assert_eq!(load_editor_window_bounds(&dir), None);
        std::fs::write(
            dir.join(EDITOR_WINDOW_FILE),
            r#"{"x":0,"y":0,"width":1440,"height":900,"maximized":"yes"}"#,
        )
        .unwrap();
        assert_eq!(load_editor_window_bounds(&dir), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn round13c_app_version_and_recordings_location_json_sync() {
        assert_eq!(APP_VERSION, env!("CARGO_PKG_VERSION"));
        let dir = std::env::temp_dir().join(format!(
            "openscreen_r13c_recloc_{}",
            openscreen_core::store::next_unique_id("rl")
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Legacy/Electron fallback: recordings-location.json alone sets recordings_dir (`DEF-7b`)
        let custom_a = dir.join("CustomCapturesA");
        std::fs::write(
            dir.join(RECORDINGS_LOCATION_FILE),
            serde_json::json!({ "recordingsDir": custom_a.to_string_lossy() }).to_string(),
        )
        .unwrap();
        let loaded_a = load_persisted_settings(&dir);
        assert_eq!(
            loaded_a.recordings_dir.as_deref(),
            Some(custom_a.to_string_lossy().as_ref())
        );
        assert_eq!(
            loaded_a.recording_prefs.recordings_dir.as_deref(),
            Some(custom_a.to_string_lossy().as_ref())
        );

        // 2. Saving custom recordings_dir writes BOTH recording-settings.json AND recordings-location.json
        let custom_b = dir.join("CustomCapturesB");
        let mut s = PersistedNativeSettings {
            recordings_dir: Some(custom_b.to_string_lossy().into_owned()),
            ..PersistedNativeSettings::default()
        };
        save_persisted_settings(&dir, &s).unwrap();
        let loc_raw = std::fs::read_to_string(dir.join(RECORDINGS_LOCATION_FILE)).unwrap();
        assert!(loc_raw.contains("CustomCapturesB"));

        // 3. Resetting to default removes recordings-location.json cleanly
        s.recordings_dir = None;
        s.recording_prefs.recordings_dir = None;
        save_persisted_settings(&dir, &s).unwrap();
        assert!(!dir.join(RECORDINGS_LOCATION_FILE).exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn round15_gemini_inline_wav_parser_wav_duration_and_paid_plan_fallback() {
        // 1. Sample rate parsing from mimeType
        assert_eq!(parse_pcm_sample_rate_from_mime("audio/L16;codec=pcm;rate=48000"), 48_000);
        assert_eq!(parse_pcm_sample_rate_from_mime("audio/L16; rate=24000"), 24_000);
        assert_eq!(parse_pcm_sample_rate_from_mime("audio/pcm"), 24_000);

        // 2. Gemini inlineData scanner finds audio in parts[1] (non-zero index!) & wraps PCM16 as WAV
        let pcm_1s_48k = vec![0u8; 48_000 * 2]; // 1.0s mono 48kHz PCM16
        let b64 = encode_base64_simple(&pcm_1s_48k);
        let payload = serde_json::json!({
            "candidates": [{
                "content": {
                    "parts": [
                        { "text": "metadata note" },
                        {
                            "inlineData": {
                                "mimeType": "audio/L16;codec=pcm;rate=48000",
                                "data": b64
                            }
                        }
                    ]
                }
            }]
        });
        let (wav, dur) = parse_gemini_inline_audio(&payload).unwrap();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert!((dur - 1.0).abs() < 1e-4, "expected 1.0s, got {dur}");
        let measured = measure_wav_duration_sec(&wav).unwrap();
        assert!((measured - 1.0).abs() < 1e-4);

        // 3. WAV duration parser skips non-data chunks (e.g. LIST) cleanly
        let mut wav_with_list = Vec::new();
        wav_with_list.extend_from_slice(&wav[0..36]);
        wav_with_list.extend_from_slice(b"LIST");
        wav_with_list.extend_from_slice(&4u32.to_le_bytes());
        wav_with_list.extend_from_slice(b"INFO");
        wav_with_list.extend_from_slice(&wav[36..]);
        let measured_list = measure_wav_duration_sec(&wav_with_list).unwrap();
        assert!((measured_list - 1.0).abs() < 1e-4);

        // 4. Paid-plan / 402 fallback detection (ElevenLabs 402 paid_plan_required, Veo billing)
        assert!(is_paid_plan_error(402, r#"{"detail":{"status":"paid_plan_required"}}"#));
        assert!(is_paid_plan_error(403, "Forbidden"));
        assert!(is_paid_plan_error(429, "Quota exceeded"));
        assert!(is_paid_plan_error(400, "Billing account required for Veo"));
        assert!(!is_paid_plan_error(200, "ok"));

        // 5. If bundled ffmpeg is available, verify WAV transcode & freeze-frame clip build work end-to-end
        if find_ffmpeg_binary().is_some() {
            let dir = std::env::temp_dir().join(format!(
                "os_r15_ffmpeg_{}",
                openscreen_core::store::next_unique_id("t")
            ));
            fs::create_dir_all(&dir).unwrap();
            let in_wav = dir.join("in.wav");
            let out_wav = dir.join("out_48k.wav");
            let out_mp4 = dir.join("synth.mp4");
            fs::write(&in_wav, &wav).unwrap();
            let transcoded_dur = transcode_audio_to_wav_48k(&in_wav, &out_wav).unwrap();
            assert!((transcoded_dur - 1.0).abs() < 0.08, "got {transcoded_dur}");
            build_freeze_frame_extension_clip(
                None,
                0.0,
                Some(&out_wav),
                transcoded_dur,
                640,
                360,
                30.0,
                &out_mp4,
            )
            .unwrap();
            assert!(out_mp4.is_file() && fs::metadata(&out_mp4).unwrap().len() > 1024);
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn round15_5_elevenlabs_focus_voices_sort_and_aurora2_inline_base64_schema() {
        // 1. Feature flags gate ElevenLabs, Gemini, HeyGen, Kokoro, & Piper cleanly while focusing on fal.ai
        const { assert!(CLOUD_TTS_FAL_ENABLED) };
        const { assert!(!CLOUD_TTS_ELEVENLABS_ENABLED) };
        const { assert!(!CLOUD_TTS_GEMINI_ENABLED) };
        const { assert!(!CLOUD_TTS_HEYGEN_ENABLED) };
        const { assert!(!LOCAL_TTS_KOKORO_ENABLED) };
        const { assert!(!LOCAL_TTS_PIPER_ENABLED) };
        assert!(TtsProviderKind::Fal.is_enabled_in_ui());
        assert!(!TtsProviderKind::ElevenLabs.is_enabled_in_ui());
        assert!(!TtsProviderKind::Gemini.is_enabled_in_ui());
        assert!(!TtsProviderKind::HeyGen.is_enabled_in_ui());
        assert!(!TtsProviderKind::Kokoro.is_enabled_in_ui());
        assert!(!TtsProviderKind::Piper.is_enabled_in_ui());
        assert_eq!(NativeTtsAudioConfig::default().tts_provider, "fal");
        assert_eq!(TTS_PROVIDER_SPECS[default_tts_provider_index()].0, "fal");
        let enabled_ids: Vec<&str> = enabled_tts_provider_specs()
            .into_iter()
            .map(|(_, id, _, _, _)| id)
            .collect();
        assert_eq!(enabled_ids, vec!["fal"]);

        // Disabled providers reject synthesis cleanly
        for disabled_id in ["elevenlabs", "gemini", "heygen", "kokoro", "piper"] {
            let err = synthesize_tts_take(&std::env::temp_dir(), disabled_id, "Kore", "hi", "key")
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("Temporarily disabled; use fal"),
                "{disabled_id}: {err}"
            );
        }

        // 2. GET /v1/voices parser sorts Pro Clone -> Cloned -> Custom -> Premade
        let payload = serde_json::json!({
            "voices": [
                { "voice_id": "v_pre_z", "name": "Zoe", "category": "premade" },
                { "voice_id": "v_clone", "name": "My Instant Voice", "category": "cloned" },
                { "voice_id": "v_pre_a", "name": "Adam", "category": "premade" },
                { "voice_id": "v_pro", "name": "Etienne Studio", "category": "professional" },
                { "voice_id": "v_gen", "name": "Narrator Design", "category": "generated" }
            ]
        });
        let parsed = parse_elevenlabs_voices_payload(&serde_json::to_vec(&payload).unwrap()).unwrap();
        assert_eq!(parsed.len(), 5);
        assert_eq!(parsed[0].voice_id, "v_pro");
        assert_eq!(parsed[0].badge.as_deref(), Some("Pro Clone"));
        assert_eq!(parsed[0].display_label(), "Etienne Studio (Pro Clone)");
        assert_eq!(parsed[1].voice_id, "v_clone");
        assert_eq!(parsed[1].badge.as_deref(), Some("Cloned"));
        assert_eq!(parsed[2].voice_id, "v_gen");
        assert_eq!(parsed[2].badge.as_deref(), Some("Custom"));
        assert_eq!(parsed[3].voice_id, "v_pre_a");
        assert_eq!(parsed[3].badge, None);
        assert_eq!(parsed[4].voice_id, "v_pre_z");

        // 3. Exact OpenAPI 3.1.0 `creatify-aurora-2` + `inline_base64` schema (zero /v1/assets!)
        let req = build_elevenlabs_aurora2_request("creatify-aurora-2", b"JPEG", b"RIFF");
        assert_eq!(req["model_id"], "creatify-aurora-2");
        assert_eq!(req["image"]["type"], "inline_base64");
        assert_eq!(req["image"]["mime_type"], "image/jpeg");
        assert_eq!(req["image"]["content_base64"], "SlBFRw==");
        assert_eq!(req["audio"]["type"], "inline_base64");
        assert_eq!(req["audio"]["mime_type"], "audio/wav");
        assert_eq!(req["audio"]["content_base64"], "UklGRg==");
        assert_eq!(req["resolution"], "720p");
        assert!(is_paid_plan_error(402, r#"{"detail":{"status":"insufficient_credits"}}"#));

        // 4. Auto-clone sentinel, default ElevenLabs model (`eleven_v4_turbo`), & delete validation
        assert_eq!(AUTO_CLONE_VOICE_ID, "__auto_clone__");
        assert_eq!(DEFAULT_ELEVENLABS_TTS_MODEL_ID, "eleven_v4_turbo");
        assert_eq!(NativeTtsAudioConfig::default().elevenlabs_model_id, "eleven_v4_turbo");
        assert_eq!(ELEVENLABS_TTS_MODELS.len(), 6);
        assert_eq!(ELEVENLABS_TTS_MODELS[0], ("eleven_v4_turbo", "Eleven v4 Turbo"));
        assert!(delete_elevenlabs_voice("", "v_123").is_err());
        assert!(delete_elevenlabs_voice("sk_test", AUTO_CLONE_VOICE_ID).is_err());
    }

    #[test]
    fn select_h264_encoder_args_handles_windows_linux_macos_and_fallback() {
        let win_lgpl = " V..... libopenh264          OpenH264 H.264\n V.S... mpeg4                MPEG-4\n";
        assert_eq!(
            select_h264_encoder_args_from_list(win_lgpl, false),
            &["-c:v", "libopenh264"]
        );

        let linux_sys = " V....D libx264              libx264 H.264 / AVC\n V.S... mpeg4                MPEG-4\n";
        assert_eq!(
            select_h264_encoder_args_from_list(linux_sys, false),
            &["-c:v", "libx264", "-preset", "veryfast", "-crf", "20"]
        );

        let mac_vt = " V....D h264_videotoolbox    VideoToolbox H.264\n V....D libx264              libx264 H.264\n";
        assert_eq!(
            select_h264_encoder_args_from_list(mac_vt, true),
            &["-c:v", "h264_videotoolbox", "-allow_sw", "1"]
        );

        let minimal = " A....D aac                  AAC\n";
        assert_eq!(
            select_h264_encoder_args_from_list(minimal, false),
            &["-c:v", "mpeg4", "-q:v", "3"]
        );
    }

    #[test]
    fn build_freeze_frame_uses_scrub_h264_encoder_args_with_short_gop() {
        let win_lgpl = " V..... libopenh264          OpenH264 H.264\n V.S... mpeg4                MPEG-4\n";
        let win_args = select_scrub_h264_encoder_args_from_list(win_lgpl, false);
        assert_eq!(win_args, vec!["-c:v", "libopenh264", "-g", "12", "-b:v", "6M"]);

        let linux_sys = " V....D libx264              libx264 H.264 / AVC\n";
        let linux_args = select_scrub_h264_encoder_args_from_list(linux_sys, false);
        assert!(linux_args.windows(2).any(|w| w == ["-g", "12"]));
        assert!(linux_args.windows(2).any(|w| w == ["-bf", "0"]));

        let mac_vt = " V....D h264_videotoolbox    VideoToolbox H.264\n";
        let mac_args = select_scrub_h264_encoder_args_from_list(mac_vt, true);
        assert!(mac_args.windows(2).any(|w| w == ["-g", "12"]));
        assert!(mac_args.windows(2).any(|w| w == ["-bf", "0"]));

        let minimal = " A....D aac                  AAC\n";
        let fallback_args = select_scrub_h264_encoder_args_from_list(minimal, false);
        assert!(fallback_args.windows(2).any(|w| w == ["-g", "12"]));

        // When bundled ffmpeg is available, verify `build_freeze_frame_from_window` produces a
        // multi-keyframe clip (short GOP `-g 12`) rather than a 1-keyframe infinite-GOP file.
        if let Some(ffmpeg) = find_ffmpeg_binary() {
            let dir = std::env::temp_dir().join(format!(
                "os_freeze_gop_{}",
                openscreen_core::store::next_unique_id("g")
            ));
            fs::create_dir_all(&dir).unwrap();
            let out_mp4 = dir.join("freeze_gop12.mp4");
            build_freeze_frame_from_window(
                None,
                0.0..=0.0,
                None,
                2.0,
                320,
                180,
                30.0,
                &out_mp4,
            )
            .unwrap();
            assert!(out_mp4.is_file());

            // Count decoded I-frames using ffmpeg's `select=eq(pict_type,I),showinfo` filter.
            let mut probe = std::process::Command::new(&ffmpeg);
            configure_hidden_command(&mut probe);
            let out = probe
                .args(["-hide_banner", "-i"])
                .arg(&out_mp4)
                .args([
                    "-vf",
                    "select=eq(pict_type\\,I),showinfo",
                    "-vsync",
                    "vfr",
                    "-f",
                    "null",
                    "-",
                ])
                .output()
                .unwrap();
            assert!(out.status.success(), "ffmpeg I-frame probe failed");
            let stderr = String::from_utf8_lossy(&out.stderr);
            let iframes = stderr
                .lines()
                .filter(|line| line.contains("Parsed_showinfo_") && line.contains(" n:"))
                .count();
            assert!(
                iframes >= 4,
                "2.0s @ 30fps freeze hold with `-g 12` must emit >= 4 keyframes (got {iframes})"
            );
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn round16_format_elevenlabs_http_error_sanitizes_json() {
        let voices_write_json = br#"{"detail":{"type":"authentication_error","code":"missing_permissions","message":"The API key you used is missing the permission voices_write to execute this operation.","status":"missing_permissions","request_id":"ee6bb4cb-1234-5678"}}"#;
        let msg_perm = format_elevenlabs_http_error("Auto-clone voice", 401, voices_write_json);
        assert!(msg_perm.contains("Voices -> Write"), "got: {msg_perm}");
        assert!(!msg_perm.contains('{') && !msg_perm.contains("detail") && !msg_perm.contains("request_id"));

        let msg_401 = format_elevenlabs_http_error(
            "ElevenLabs speech",
            401,
            br#"{"detail":{"status":"invalid_api_key","message":"Invalid API key","request_id":"abc123"}}"#,
        );
        assert!(msg_401.contains("HTTP 401") && msg_401.contains("Voice & Lip-Sync"), "got: {msg_401}");
        assert!(!msg_401.contains('{') && !msg_401.contains("request_id"));

        let msg_402 = format_elevenlabs_http_error(
            "Webcam avatar",
            402,
            br#"{"detail":{"type":"payment_required","code":"paid_plan_required","message":"This endpoint requires a Pro plan or above.","status":"paid_plan_required"}}"#,
        );
        assert!(
            msg_402.contains("ElevenLabs Pro plan or above") && msg_402.contains("/v1/flows/video"),
            "got: {msg_402}"
        );
        assert!(!msg_402.contains("switch voice"), "must never say switch voice: {msg_402}");
        assert!(!msg_402.contains('{') && !msg_402.contains("request_id"));

        let msg_quota = format_elevenlabs_http_error(
            "ElevenLabs speech",
            402,
            br#"{"detail":{"code":"quota_exceeded","message":"Not enough credits left","status":"quota_exceeded"}}"#,
        );
        assert!(
            msg_quota.contains("credit balance exhausted") && msg_quota.contains("elevenlabs.io"),
            "got: {msg_quota}"
        );

        let msg_tts_perm = format_elevenlabs_http_error(
            "ElevenLabs speech",
            401,
            br#"{"detail":{"status":"missing_permissions","message":"The API key is missing the permission text_to_speech"}}"#,
        );
        assert!(
            msg_tts_perm.contains("Text to Speech -> Access") && msg_tts_perm.contains("Setup Guide"),
            "got: {msg_tts_perm}"
        );

        let msg_user_perm = format_elevenlabs_http_error(
            "Subscription",
            401,
            br#"{"detail":{"status":"missing_permissions","message":"missing user_read"}}"#,
        );
        assert!(
            msg_user_perm.contains("User -> Read") && msg_user_perm.contains("Setup Guide"),
            "got: {msg_user_perm}"
        );

        let msg_vid_perm = format_elevenlabs_http_error(
            "Webcam avatar",
            401,
            br#"{"detail":{"status":"missing_permissions","message":"missing flows permission"}}"#,
        );
        assert!(
            msg_vid_perm.contains("Image & Video -> Access") && msg_vid_perm.contains("Setup Guide"),
            "got: {msg_vid_perm}"
        );

        let sub_creator = parse_elevenlabs_subscription_payload(
            br#"{"tier":"creator","character_count":12500,"character_limit":100000}"#,
        )
        .unwrap();
        assert_eq!(sub_creator, ("creator".into(), Some(12500), Some(100000), false));
        let sub_pro = parse_elevenlabs_subscription_payload(
            br#"{"tier":"pro","character_count":500,"character_limit":500000}"#,
        )
        .unwrap();
        assert_eq!(sub_pro, ("pro".into(), Some(500), Some(500000), true));

        let caps_creator = ElevenLabsKeyCapabilities {
            valid_key: true,
            has_voices_read: true,
            voice_count: Some(3),
            has_user_read: true,
            tier: Some("creator".into()),
            character_count: Some(12500),
            character_limit: Some(100000),
            supports_pip_avatar: Some(false),
            error_hint: None,
        };
        assert_eq!(
            caps_creator.summary_line(),
            "Key active · 3 voices · Plan: Creator (PiP avatar requires Pro+)"
        );
        let caps_no_user = ElevenLabsKeyCapabilities {
            valid_key: true,
            has_voices_read: true,
            voice_count: Some(3),
            has_user_read: false,
            ..Default::default()
        };
        assert_eq!(
            caps_no_user.summary_line(),
            "Key active · 3 voices · Enable User -> Read for plan info"
        );

        let msg_429 = format_elevenlabs_http_error(
            "ElevenLabs speech",
            429,
            br#"{"detail":{"status":"too_many_requests","message":"Rate limit"}}"#,
        );
        assert!(msg_429.contains("HTTP 429"), "got: {msg_429}");

        let long_msg = "x".repeat(260);
        let generic_body = format!(r#"{{"detail":{{"message":"{long_msg}","request_id":"req_999"}}}}"#);
        let msg_gen = format_elevenlabs_http_error("ElevenLabs speech", 500, generic_body.as_bytes());
        assert!(msg_gen.chars().count() <= 160, "len={}", msg_gen.chars().count());
        assert!(!msg_gen.contains('{') && !msg_gen.contains("detail") && !msg_gen.contains("request_id"));
    }

    #[test]
    fn filmed_lipsync_uses_the_current_motion_instead_of_the_previous_phrase() {
        for duration in [1.0, 7.04, 12.0] {
            let end = WebcamReference::FilmedPassage.sample_end(4.0, duration);
            assert!((end - duration.max(2.5) - 4.0).abs() < 1e-6);
            assert_eq!(WebcamReference::Presenter.sample_end(4.0, duration), 4.0);
            assert_eq!(WebcamReference::Insertion.sample_end(4.0, duration), 4.0);
        }
    }

    // Bound the wait so a missing status or cancellation request fails the test.
    fn reply_to_fal_client(server: &std::net::TcpListener, status: &str, body: &str) -> String {
        use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
        use std::time::{Duration, Instant};

        let deadline = Instant::now() + Duration::from_secs(5);
        server.set_nonblocking(true).unwrap();
        let mut client = loop {
            match server.accept() {
                Ok((client, _)) => break client,
                Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => panic!("missing queue request for {status}: {e}"),
            }
        };
        client.set_nonblocking(false).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut reader = BufReader::new(&client);
        let mut request = String::new();
        reader.read_line(&mut request).unwrap();
        let mut len = 0;
        for line in reader.by_ref().lines() {
            let line = line.unwrap();
            if line.is_empty() {
                break;
            }
            if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                len = size.trim().parse::<usize>().unwrap();
            }
        }
        reader.read_exact(&mut vec![0; len]).unwrap();
        write!(client, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        request.trim().to_owned()
    }

    #[test]
    fn fal_progress_follows_queue_then_processing_then_download() {
        use std::net::TcpListener;
        use std::sync::atomic::AtomicBool;

        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            for body in [
                r#"{"request_id":"test","status":"IN_QUEUE","queue_position":3}"#,
                r#"{"status":"IN_PROGRESS","queue_position":0}"#,
                r#"{"status":"COMPLETED"}"#,
                r#"{"ok":true}"#,
            ] {
                reply_to_fal_client(&server, "200 OK", body);
            }
        });
        let mut states = vec![];
        let result = fal_queue_run_with_base(
            &base, "local-test", "example", &serde_json::json!({}),
            &AtomicBool::new(false), &mut |s| states.push(s),
        ).unwrap();
        worker.join().unwrap();
        assert_eq!(result["ok"], true);
        assert_eq!(states, [
            FalProgress::Submitting, FalProgress::Queued(Some(3)),
            FalProgress::Processing, FalProgress::Downloading,
        ]);
        assert_eq!(FalProgress::from_status(&serde_json::json!({"status":"IN_QUEUE"})),
            FalProgress::Queued(None));
    }

    #[test]
    fn a_refused_submission_is_sent_again_but_an_accepted_one_never_is() {
        use std::sync::atomic::AtomicBool;

        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            [
                ("429 Too Many Requests", "{}"),
                ("200 OK", r#"{"request_id":"test","status":"IN_QUEUE"}"#),
                ("429 Too Many Requests", "{}"),
                ("200 OK", r#"{"status":"COMPLETED"}"#),
                ("200 OK", r#"{"ok":true}"#),
            ]
            .map(|(status, body)| reply_to_fal_client(&server, status, body))
        });
        let result = fal_queue_run_with_base(
            &base, "local-test", "example", &serde_json::json!({}),
            &AtomicBool::new(false), &mut |_| {},
        ).unwrap();
        assert_eq!(result["ok"], true);
        let methods = worker.join().unwrap().map(|r| r.split(' ').next().unwrap().to_owned());
        assert_eq!(methods, ["POST", "POST", "GET", "GET", "GET"]);
    }

    #[test]
    fn fal_cancel_requires_the_same_queue_and_request() {
        let base = "https://queue.example";
        let ticket = |url: &str| serde_json::json!({"cancel_url": url, "request_id": "job-1"});
        let url = "https://queue.example/app/requests/job-1/cancel";
        assert_eq!(fal_cancel_url(base, &ticket(url)), Some(url));
        for other in [
            "https://queue.example.other/app/requests/job-1/cancel",
            "https://queue.example/app/requests/job-2/cancel",
            "https://queue.example/app/requests/job-1/status",
            "",
        ] {
            assert!(fal_cancel_url(base, &ticket(other)).is_none());
        }
    }

    #[test]
    fn fal_cancel_reaches_the_submitted_job_and_stops_local_processing() {
        use std::sync::atomic::{AtomicBool, Ordering};
        for (stage, status) in [
            (FalProgress::Queued(None), "200 OK"),
            (FalProgress::Processing, "202 Accepted"),
            (FalProgress::Processing, "400 Bad Request"),
        ] {
            let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", server.local_addr().unwrap());
            // The queue's app path can differ from the submitted model path.
            let initial = serde_json::json!({
                "request_id": "test",
                "status": "IN_QUEUE",
                "cancel_url": format!("{base}/example/requests/test/cancel")
            });
            let worker = std::thread::spawn(move || {
                let post = reply_to_fal_client(&server, "200 OK", &initial.to_string());
                assert_eq!(post, "POST /example/variant HTTP/1.1");
                if stage == FalProgress::Processing {
                    let poll = reply_to_fal_client(&server, "200 OK", r#"{"status":"IN_PROGRESS"}"#);
                    assert!(poll.starts_with("GET "));
                }
                reply_to_fal_client(&server, status, "{}")
            });
            let cancelled = AtomicBool::new(false);
            let error = fal_queue_run_with_base(
                &base, "local-test", "example/variant", &serde_json::json!({}),
                &cancelled, &mut |event| {
                    if event == stage {
                        cancelled.store(true, Ordering::Relaxed);
                    }
                },
            ).unwrap_err();
            assert!(error.to_string().contains("cancelled"));
            assert_eq!(worker.join().unwrap(), "PUT /example/requests/test/cancel HTTP/1.1");
        }
    }

    #[test]
    fn legacy_camera_switch_is_ignored_without_losing_lip_sync_settings() {
        let config = NativeTtsAudioConfig {
            fal_video_model: "sync-lipsync-v2-pro".into(),
            fal_video_resolution: "1080p".into(),
            fal_lipsync_mode: "loop".into(),
            ..Default::default()
        };
        let current = serde_json::to_value(&config).unwrap();
        assert!(current.get("animateWebcamOnInsert").is_none());
        for enabled in [true, false] {
            let mut legacy = current.clone();
            legacy["animateWebcamOnInsert"] = serde_json::json!(enabled);
            let restored: NativeTtsAudioConfig = serde_json::from_value(legacy).unwrap();
            assert_eq!(restored, config);
        }
    }

    #[test]
    fn auto_transcribe_import_defaults_off_and_preserves_saved_true() {
        let default_cfg = NativeTtsAudioConfig::default();
        assert!(!default_cfg.auto_transcribe_import);

        let dir = std::env::temp_dir().join(format!(
            "openscreen_auto_transcribe_optin_{}",
            openscreen_core::store::next_unique_id("stt_optin")
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // Fresh install without tts-config.json keeps auto-transcribe off by default (#1733).
        let fresh = load_persisted_settings(&dir);
        assert!(!fresh.tts_audio_config.auto_transcribe_import);

        // Existing user who explicitly opted in (autoTranscribeImport: true) keeps it enabled.
        let mut opted_in = PersistedNativeSettings::default();
        opted_in.tts_audio_config.auto_transcribe_import = true;
        save_persisted_settings(&dir, &opted_in).unwrap();
        let reloaded_true = load_persisted_settings(&dir);
        assert!(reloaded_true.tts_audio_config.auto_transcribe_import);

        // Legacy/partial tts-config.json omitting autoTranscribeImport defaults to false.
        let mut partial = serde_json::to_value(&default_cfg).unwrap();
        partial.as_object_mut().unwrap().remove("autoTranscribeImport");
        std::fs::write(
            dir.join(TTS_CONFIG_FILE),
            serde_json::to_string_pretty(&partial).unwrap(),
        )
        .unwrap();
        let reloaded_partial = load_persisted_settings(&dir);
        assert!(!reloaded_partial.tts_audio_config.auto_transcribe_import);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn round18_fal_unified_provider_shared_vault_errors_and_payloads() {
        use openscreen_core::secrets::{llm_secret_account, InMemorySecretStore};

        // 1. Shared vault account (`openscreen.llm.fal`) + fallback (`openscreen.tts.fal`)
        assert_eq!(tts_secret_account("fal"), llm_secret_account("fal"));
        assert_eq!(tts_secret_account("fal"), "openscreen.llm.fal");
        assert_eq!(normalize_llm_provider_id("fal.ai"), "fal");
        assert_eq!(normalize_llm_provider_id("fal-ai"), "fal");
        assert!(provider_supports_reasoning("fal"));

        let vault = InMemorySecretStore::new();
        vault
            .set_secret(&llm_secret_account("fal"), &SecretString::new("fal-shared-key-01"))
            .unwrap();
        let (resolved, src) = resolve_tts_api_key(&vault, "fal").unwrap();
        assert_eq!(src, CredentialSource::Vault);
        assert_eq!(resolved.unwrap().expose(), "fal-shared-key-01");

        // Fallback to legacy `openscreen.tts.fal` when `openscreen.llm.fal` is empty
        vault.delete_secret(&llm_secret_account("fal")).unwrap();
        vault
            .set_secret("openscreen.tts.fal", &SecretString::new("fal-legacy-tts-key"))
            .unwrap();
        let (fb, fb_src) = resolve_tts_api_key(&vault, "fal").unwrap();
        assert_eq!(fb_src, CredentialSource::Vault);
        assert_eq!(fb.unwrap().expose(), "fal-legacy-tts-key");

        // 2. Curated model lists & persisted NativeTtsAudioConfig defaults/round-trip
        assert_eq!(FAL_VOICE_MODELS.len(), 5);
        assert_eq!(FAL_VOICE_MODELS[0].0, DEFAULT_FAL_VOICE_MODEL_ID);
        assert!(FAL_VOICE_MODELS.iter().any(|(id, _)| *id == "elevenlabs-v4-turbo"));
        assert!(FAL_VOICE_MODELS.iter().any(|(id, _)| *id == "elevenlabs-v4"));
        assert!(!fal_voice_model_uses_cloning("elevenlabs-v4-turbo"));
        assert!(!fal_voice_model_uses_cloning("elevenlabs-v4"));
        assert!(fal_voice_model_uses_cloning("minimax-2.8-hd"));
        assert_eq!(FAL_VIDEO_MODELS.len(), 3);
        assert_eq!(FAL_VIDEO_MODELS[0].0, DEFAULT_FAL_VIDEO_MODEL_ID);
        assert_eq!(FAL_PHOTO_AVATAR_MODELS.len(), 3);
        assert_eq!(FAL_PHOTO_AVATAR_MODELS[0].0, DEFAULT_FAL_AVATAR_MODEL_ID);
        assert_eq!(fal_normalize_avatar_model("kling-avatar-v2-pro"), "kling-avatar-v2-pro");
        assert_eq!(fal_normalize_avatar_model("sync-lipsync-v2"), DEFAULT_FAL_AVATAR_MODEL_ID);
        assert_eq!(
            fal_avatar_model_endpoint("kling-avatar-v2-pro"),
            "fal-ai/kling-video/ai-avatar/v2/pro"
        );
        assert_eq!(fal_normalize_lipsync_video_model("omnihuman-v1.5"), DEFAULT_FAL_VIDEO_MODEL_ID);
        assert_eq!(fal_video_resolution_max_height("480p"), 480);
        assert_eq!(fal_video_resolution_max_height("720p"), 720);
        assert_eq!(fal_video_resolution_max_height("1080p"), 1080);
        assert_eq!(FAL_LLM_DEFAULT_MODELS[0], "google/gemini-4-hydrogen");

        let mut cfg = NativeTtsAudioConfig::default();
        assert_eq!(cfg.tts_provider, "fal");
        assert_eq!(cfg.fal_voice_model, "minimax-2.8-hd");
        assert_eq!(cfg.fal_video_model, "sync-lipsync-v2");
        assert_eq!(cfg.fal_video_resolution, "720p");
        assert_eq!(cfg.fal_lipsync_mode, "bounce");
        assert_eq!(cfg.fal_minimax_voice_id, None);
        cfg.fal_minimax_voice_id = Some("voice_mm_cached_123".into());
        cfg.fal_voice_model = "qwen3-tts-1.7b".into();
        cfg.fal_video_model = "omnihuman-v1.5".into();
        cfg.fal_video_resolution = "1080p".into();
        cfg.fal_lipsync_mode = "cut_off".into();
        let rt: NativeTtsAudioConfig =
            serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(rt.fal_minimax_voice_id.as_deref(), Some("voice_mm_cached_123"));
        assert_eq!(rt.fal_voice_model, "qwen3-tts-1.7b");
        assert_eq!(rt.fal_video_model, "omnihuman-v1.5");
        assert_eq!(rt.fal_video_resolution, "1080p");
        assert_eq!(rt.fal_lipsync_mode, "cut_off");

        // 3. `format_fal_http_error` — clean human-readable messages with zero raw JSON
        let e401 = format_fal_http_error(
            "fal.ai speech",
            401,
            br#"{"detail":"Invalid API key","request_id":"req_abc"}"#,
        );
        assert!(e401.contains("HTTP 401") && e401.contains("Voice & Lip-Sync"), "got: {e401}");
        assert!(!e401.contains('{') && !e401.contains("detail") && !e401.contains("request_id"));

        let e402 = format_fal_http_error(
            "fal.ai speech",
            402,
            br#"{"detail":"Exhausted balance. Top up your credits."}"#,
        );
        assert!(e402.contains("fal.ai/dashboard/billing"), "got: {e402}");
        assert!(!e402.contains('{'));

        let e403_bal = format_fal_http_error(
            "fal.ai speech",
            403,
            br#"{"detail":"User is locked. Reason: Exhausted balance."}"#,
        );
        assert!(e403_bal.contains("fal.ai/dashboard/billing"), "got: {e403_bal}");

        let e422 = format_fal_http_error(
            "MiniMax Speech",
            422,
            br#"{"detail":[{"loc":["body","prompt"],"msg":"Field required","type":"missing"}]}"#,
        );
        assert!(e422.contains("MiniMax Speech") && e422.contains("Field required"), "got: {e422}");
        assert!(!e422.contains('{') && !e422.contains('[') && !e422.contains("detail"));

        let e429 = format_fal_http_error("fal.ai speech", 429, br#"{"detail":"Too many requests"}"#);
        assert!(e429.contains("HTTP 429") && e429.contains("rate limit"), "got: {e429}");

        // 4. All `fal.ai` voice & video payload builders
        let mm_default = build_fal_minimax_tts_payload("Bonjour tout le monde", "");
        assert_eq!(mm_default["prompt"], "Bonjour tout le monde");
        assert_eq!(mm_default["voice_setting"]["voice_id"], "Wise_Woman");
        assert_eq!(mm_default["voice_setting"]["emotion"], "neutral");
        assert_eq!(mm_default["audio_setting"]["sample_rate"], 32000);
        assert_eq!(mm_default["audio_setting"]["format"], "mp3");
        assert_eq!(mm_default["audio_setting"]["channel"], 1);
        assert_eq!(mm_default["language_boost"], "auto");

        let mm_cloned = build_fal_minimax_tts_payload("Hello", "custom_mm_42");
        assert_eq!(mm_cloned["voice_setting"]["voice_id"], "custom_mm_42");

        let cb_url = build_fal_chatterbox_tts_payload(
            "Salut l'équipe",
            "https://v3.fal.media/files/ref.wav",
            Some("fr"),
        );
        assert_eq!(cb_url["text"], "Salut l'équipe");
        assert_eq!(cb_url["voice"], "https://v3.fal.media/files/ref.wav");
        assert_eq!(cb_url["custom_audio_language"], "french");

        let cb_preset = build_fal_chatterbox_tts_payload("Hello world", "", Some("en"));
        assert_eq!(cb_preset["voice"], "english");
        assert!(cb_preset.get("custom_audio_language").is_none());

        let qw_emb = build_fal_qwen3_tts_payload(
            "Bonjour",
            "https://v3.fal.media/files/spk.safetensors",
            Some("fr"),
        );
        assert_eq!(qw_emb["speaker_voice_embedding_file_url"], "https://v3.fal.media/files/spk.safetensors");
        assert_eq!(qw_emb["language"], "French");
        assert!(qw_emb.get("voice").is_none());

        let qw_preset = build_fal_qwen3_tts_payload("Hello", "", Some("auto"));
        assert_eq!(qw_preset["voice"], "Vivian");
        assert_eq!(qw_preset["language"], "Auto");

        let el_fal = build_fal_elevenlabs_tts_payload("Bonjour tout le monde");
        assert_eq!(el_fal["text"], "Bonjour tout le monde");

        let never_cancel = std::sync::atomic::AtomicBool::new(false);
        let dummy_wav = std::env::temp_dir().join("nonexistent_preset_test.wav");
        assert_eq!(
            fal_clone_voice_from_recording(
                "",
                "elevenlabs-v4-turbo",
                &dummy_wav,
                None,
                &never_cancel,
                &mut |_| {}
            )
            .unwrap(),
            ""
        );
        assert_eq!(
            fal_clone_voice_from_recording(
                "",
                "elevenlabs-v4",
                &dummy_wav,
                None,
                &never_cancel,
                &mut |_| {}
            )
            .unwrap(),
            ""
        );

        assert_eq!(fal_video_model_endpoint("sync-lipsync-v2"), ("fal-ai/sync-lipsync/v2", true));
        assert_eq!(fal_video_model_endpoint("sync-lipsync-v2-pro"), ("fal-ai/sync-lipsync/v2/pro", true));
        assert_eq!(fal_video_model_endpoint("sync-lipsync-1.9"), ("fal-ai/sync-lipsync", true));
        assert_eq!(fal_video_model_endpoint("omnihuman-v1.5"), ("fal-ai/bytedance/omnihuman/v1.5", false));
        assert_eq!(fal_video_model_endpoint("creatify-aurora"), ("fal-ai/creatify/aurora", false));

        let lip = build_fal_lipsync_video_payload(
            "https://fal.media/cam.mp4",
            "https://fal.media/a.wav",
            "bounce",
        );
        assert_eq!(lip["video_url"], "https://fal.media/cam.mp4");
        assert_eq!(lip["audio_url"], "https://fal.media/a.wav");
        assert_eq!(lip["sync_mode"], "bounce");

        let lip_cut = build_fal_lipsync_video_payload(
            "https://fal.media/cam.mp4",
            "https://fal.media/a.wav",
            "cut_off",
        );
        assert_eq!(lip_cut["sync_mode"], "cut_off");

        let av = build_fal_avatar_video_payload(
            "https://fal.media/face.jpg",
            "https://fal.media/a.wav",
            "720p",
        );
        assert_eq!(av["image_url"], "https://fal.media/face.jpg");
        assert_eq!(av["audio_url"], "https://fal.media/a.wav");
        assert_eq!(av["resolution"], "720p");

        let av_hd = build_fal_avatar_video_payload(
            "https://fal.media/face.jpg",
            "https://fal.media/a.wav",
            "1080p",
        );
        assert_eq!(av_hd["resolution"], "1080p");
    }

    #[test]
    fn round19_ensure_min_wav_duration_extends_short_sample_for_minimax() {
        let Some(ffmpeg) = find_ffmpeg_binary() else {
            return;
        };
        let dir = std::env::temp_dir().join(format!(
            "os_wav_ext_{}",
            openscreen_core::store::next_unique_id("t")
        ));
        fs::create_dir_all(&dir).unwrap();
        let short_wav = dir.join("short_6s.wav");
        // Create a valid 6.0 s 44.1 kHz mono PCM16 WAV (matches user's ~6.67s recording sample)
        let samples = 44_100usize * 6;
        let pcm = vec![0u8; samples * 2];
        let wav_bytes = wrap_pcm16_as_wav(&pcm, 44_100, 1);
        fs::write(&short_wav, &wav_bytes).unwrap();
        let orig_dur = measure_wav_duration_sec(&fs::read(&short_wav).unwrap()).unwrap();
        assert!((orig_dur - 6.0).abs() < 0.05, "orig_dur={orig_dur}");

        let extended = ensure_min_wav_duration(&ffmpeg, &short_wav, 10.5).unwrap();
        assert_ne!(extended, short_wav);
        let ext_dur = measure_wav_duration_sec(&fs::read(&extended).unwrap()).unwrap();
        assert!(
            ext_dur >= 11.0,
            "extended WAV must be >= 11.0s for MiniMax voice-clone (got {ext_dur:.2}s)"
        );

        // Already-long WAV is returned unchanged without re-encoding
        let untouched = ensure_min_wav_duration(&ffmpeg, &extended, 10.5).unwrap();
        assert_eq!(untouched, extended);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn transport_clock_export_credit_and_touch_cursor_sprites_persist_and_resolve() {
        let dir = std::env::temp_dir().join(format!(
            "os_settings_rc15_{}",
            openscreen_core::store::next_unique_id("s")
        ));
        fs::create_dir_all(&dir).unwrap();

        let def = load_persisted_settings(&dir);
        assert_eq!(
            def.transport_clock,
            openscreen_core::audio_live::TransportClockMode::Timeline
        );
        assert!(!def.export_credit, "Made with OpenScreen credit must default OFF");

        let mut custom = def;
        custom.transport_clock = openscreen_core::audio_live::TransportClockMode::Output;
        custom.export_credit = true;
        save_persisted_settings(&dir, &custom).unwrap();

        let reloaded = load_persisted_settings(&dir);
        assert_eq!(
            reloaded.transport_clock,
            openscreen_core::audio_live::TransportClockMode::Output
        );
        assert!(reloaded.export_credit);

        // Touch cursor theme resolves every state to cursors/touch/disk.png with centered hotspot (0.5, 0.5)
        assert!(CURSOR_THEME_IDS.iter().any(|&(id, _)| id == "touch"));
        let touch_sprites = resolve_cursor_sprite_entries("touch");
        assert!(!touch_sprites.is_empty());
        assert!(touch_sprites.iter().all(|s| {
            s.path.replace('\\', "/").ends_with("cursors/touch/disk.png")
                && (s.hotspot_x - 0.5).abs() < 1e-6
                && (s.hotspot_y - 0.5).abs() < 1e-6
                && s.sculpt.is_none()
                && s.glass.is_none()
        }));

        let _ = fs::remove_dir_all(&dir);
    }
}
