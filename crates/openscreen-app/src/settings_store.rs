//! Native persisted configuration & runtime probing for AI / LLM, STT (Whisper),
//! TTS / HeyGen providers, bundled assets, ONNX Runtime, and FFmpeg discovery.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use openscreen_core::ai::get_provider_definition;
use openscreen_core::secrets::{
    resolve_provider_api_key, AudioConfig, CredentialSource, LlmConfig, McpSettings, SecretStore,
    SecretString, AUDIO_CONFIG_FILE, LLM_CONFIG_FILE, MCP_SETTINGS_FILE,
};
use openscreen_core::stt::{
    resolve_model_paths, verify_sha256_file, SttModelSpec, SILERO_VAD_MODEL, STT_MODELS,
    WHISPER_MODEL,
};

pub const APP_VERSION: &str = "2.5.0";
pub const TTS_CONFIG_FILE: &str = "tts-config.json";
pub const RECORDINGS_LOCATION_FILE: &str = "recordings-location.json";

/// Canonical LLM provider specs matching `openscreen_core::ai::PROVIDER_DEFINITIONS`.
/// Index 0 remains `"google"` for persisted-settings compatibility; UI displays all 8 in v2.5.0 order.
pub const LLM_PROVIDER_SPECS: &[(&str, &str)] = &[
    ("google", "Gemini API"),
    ("openai", "OpenAI API"),
    ("anthropic", "Claude API"),
    ("mistral", "Mistral API"),
    ("openrouter", "OpenRouter API"),
    ("minimax", "MiniMax API"),
    ("minimax-token-plan", "MiniMax Token Plan"),
    ("openai-compatible", "OpenAI Compatible"),
];

/// Canonical TTS & HeyGen specs `(id, display_label, default_voice, is_local)`.
pub const TTS_PROVIDER_SPECS: &[(&str, &str, &str, bool)] = &[
    ("gemini", "Gemini TTS", "Kore", false),
    ("elevenlabs", "ElevenLabs", "21m00Tcm4TlvDq8ikWAM", false),
    ("kokoro", "Kokoro (Local)", "af_heart", true),
    ("piper", "Piper (Local)", "fr_FR-upmc-medium", true),
    ("heygen", "HeyGen", "default", false),
];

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
    matches!(provider_id, "openai" | "anthropic" | "google" | "openrouter")
}

/// Compare two semver strings such as `"2.5.0"` and `"v2.6.1"`.
pub fn compare_semver(current: &str, latest: &str) -> std::cmp::Ordering {
    fn parse_parts(s: &str) -> (u64, u64, u64) {
        let core = s.trim().trim_start_matches(['v', 'V']);
        let main = core.split(['-', '+']).next().unwrap_or(core);
        let mut it = main.split('.');
        let maj = it.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let min = it.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let pat = it.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        (maj, min, pat)
    }
    parse_parts(current).cmp(&parse_parts(latest))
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
        .unwrap_or("https://github.com/siddharthvaddem/openscreen/releases/latest")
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
        .unwrap_or("https://api.github.com/repos/siddharthvaddem/openscreen/releases/latest");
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
        let _ = (current_version, endpoint);
        anyhow::bail!("Native HTTPS update check not implemented on this target")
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
    pub whisper_model: String,
    pub stt_language: String,
    pub auto_transcribe_import: bool,
    pub voice_enhance_enabled: bool,
    pub mute_recording: bool,
}

impl Default for NativeTtsAudioConfig {
    fn default() -> Self {
        Self {
            tts_provider: "gemini".to_string(),
            tts_voice: "Kore".to_string(),
            whisper_model: "Base".to_string(),
            stt_language: "auto".to_string(),
            auto_transcribe_import: true,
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
    #[serde(default)]
    pub countdown_sec: u8,
    #[serde(default)]
    pub recordings_dir: Option<String>,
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
            countdown_sec: 0,
            recordings_dir: None,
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
    successful_exports: u32,
    #[serde(default)]
    star_prompt_dismissed: bool,
}

const RECORDING_CONFIG_FILE: &str = "recording-settings.json";

impl Default for PersistedNativeSettings {
    fn default() -> Self {
        let default_model = get_provider_definition("google")
            .map(|d| d.default_model)
            .unwrap_or("gemini-3-flash-preview");
        Self {
            llm_config: LlmConfig {
                provider: "google".to_string(),
                model: default_model.to_string(),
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

pub fn default_app_config_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed)
                    .join("Library")
                    .join("Application Support")
                    .join("OpenScreen");
            }
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let trimmed = appdata.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("OpenScreen");
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("openscreen");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(".config").join("openscreen");
        }
    }
    std::env::temp_dir().join("openscreen-native")
}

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
    format!("openscreen.tts.{tts_id}")
}

pub fn resolve_tts_api_key(
    vault: &dyn SecretStore,
    tts_id: &str,
) -> Result<(Option<SecretString>, CredentialSource)> {
    let env_keys: &[&str] = match tts_id {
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
                countdown_sec: parsed.rec_countdown_sec,
                recordings_dir: parsed.recordings_dir,
            };
            out.successful_exports = parsed.successful_exports;
            out.star_prompt_dismissed = parsed.star_prompt_dismissed;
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
            successful_exports: settings.successful_exports,
            star_prompt_dismissed: settings.star_prompt_dismissed,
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

/// Find an installed Whisper `.bin` model across canonical `stt-models/whisper-ggml/` and legacy `models/` (`STT-3`).
pub fn resolve_installed_whisper_model(
    config_or_models_dir: &Path,
    preferred_filename_hint: Option<&str>,
) -> Option<PathBuf> {
    let stt_root = default_stt_models_dir(config_or_models_dir);
    let canonical = resolve_model_paths(&stt_root);
    let mut search_dirs = vec![
        stt_root.join(WHISPER_MODEL.cache_dir),
        stt_root.clone(),
        config_or_models_dir.join("models"),
        config_or_models_dir.to_path_buf(),
    ];
    if let Some(parent) = config_or_models_dir.parent() {
        search_dirs.push(parent.join("stt-models").join(WHISPER_MODEL.cache_dir));
    }
    if let Some(hint) = preferred_filename_hint.filter(|h| !h.trim().is_empty()) {
        for dir in &search_dirs {
            let cand = dir.join(hint);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if canonical.whisper_path.is_file() {
        return Some(canonical.whisper_path);
    }
    for dir in &search_dirs {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file()
                    && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                        n.starts_with("ggml-")
                            && n.ends_with(".bin")
                            && !n.contains("silero")
                    })
                {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// Find installed Silero VAD `.bin` model across canonical `stt-models/whisper-ggml/` and legacy `models/` (`STT-3`).
pub fn resolve_installed_vad_model(config_or_models_dir: &Path) -> Option<PathBuf> {
    let stt_root = default_stt_models_dir(config_or_models_dir);
    let canonical = resolve_model_paths(&stt_root);
    if canonical.vad_path.is_file() {
        return Some(canonical.vad_path);
    }
    for dir in [
        stt_root.join(SILERO_VAD_MODEL.cache_dir),
        stt_root.join("whisper-ggml"),
        stt_root.join("silero-vad"),
        config_or_models_dir.join("models"),
        config_or_models_dir.to_path_buf(),
    ] {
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
    let whisper_model_path = resolve_installed_whisper_model(config_or_models_dir, None);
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
    if let Some(existing_whisper) = resolve_installed_whisper_model(config_dir, None) {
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

fn download_stt_model_spec(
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
    let ms = timeout.as_millis().min(60_000) as i32;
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

fn http_request_bytes(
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

pub fn synthesize_tts_take(
    config_dir: &Path,
    tts_id: &str,
    voice: &str,
    text: &str,
    api_key: &str,
) -> Result<TtsSynthesisResult> {
    use anyhow::bail;
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    let out_dir = config_dir.join("tts_cache");
    fs::create_dir_all(&out_dir)?;
    let take_id = openscreen_core::store::next_unique_id("tts");
    let timeout = Duration::from_secs(45);

    match tts_id {
        "elevenlabs" => {
            let voice_id = if voice.trim().is_empty() {
                "21m00Tcm4TlvDq8ikWAM"
            } else {
                voice.trim()
            };
            let url = format!("https://api.elevenlabs.io/v1/text-to-speech/{voice_id}");
            let body = serde_json::json!({
                "text": text,
                "model_id": "eleven_multilingual_v2"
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
                bail!("ElevenLabs HTTP {status}: {}", String::from_utf8_lossy(&resp));
            }
            let out_path = out_dir.join(format!("{take_id}.mp3"));
            fs::write(&out_path, &resp)?;
            Ok(TtsSynthesisResult {
                file_path: out_path,
                duration_sec: ((text.split_whitespace().count() as f64) * 0.42).max(1.5),
                summary: format!("ElevenLabs synthesized ({} KB)", resp.len() / 1024),
            })
        }
        "gemini" => {
            let vname = if voice.trim().is_empty() {
                "Kore"
            } else {
                voice.trim()
            };
            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash-preview-tts:generateContent?key={api_key}"
            );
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
                &url,
                &[("Content-Type", "application/json")],
                Some(&body_bytes),
                timeout,
            )?;
            if !(200..300).contains(&status) {
                bail!("Gemini TTS HTTP {status}: {}", String::from_utf8_lossy(&resp));
            }
            let val: serde_json::Value = serde_json::from_slice(&resp)?;
            let b64 = val["candidates"][0]["content"]["parts"][0]["inlineData"]["data"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("Gemini TTS response missing inlineData audio"))?;
            let pcm = decode_base64_simple(b64)?;
            let dur = ((pcm.len() as f64) / (24_000.0 * 2.0)).max(0.8);
            let wav = wrap_pcm16_as_wav(&pcm, 24_000, 1);
            let out_path = out_dir.join(format!("{take_id}.wav"));
            fs::write(&out_path, &wav)?;
            Ok(TtsSynthesisResult {
                file_path: out_path,
                duration_sec: dur,
                summary: format!("Gemini TTS synthesized ({dur:.1}s)"),
            })
        }
        "heygen" => {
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
            let out_path = out_dir.join(format!("{take_id}.mp3"));
            fs::write(&out_path, &audio_bytes)?;
            Ok(TtsSynthesisResult {
                file_path: out_path,
                duration_sec: ((text.split_whitespace().count() as f64) * 0.42).max(1.5),
                summary: format!("HeyGen TTS synthesized ({} KB)", audio_bytes.len() / 1024),
            })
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
            Ok(TtsSynthesisResult {
                file_path: out_path,
                duration_sec: ((text.split_whitespace().count() as f64) * 0.42).max(1.5),
                summary: "Piper local TTS synthesized".into(),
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
            Ok(TtsSynthesisResult {
                file_path: out_path,
                duration_sec: ((text.split_whitespace().count() as f64) * 0.42).max(1.5),
                summary: "Kokoro local TTS synthesized".into(),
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

/// Resolve the MediaPipe selfie segmentation ONNX model shipped under `public/mediapipe/`.
pub fn resolve_selfie_segmentation_model() -> Option<PathBuf> {
    let resolved = resolve_bundled_asset_path(
        "mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx",
    );
    let p = PathBuf::from(&resolved);
    p.is_file().then_some(p)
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
];

/// Resolve cursor sprites for `theme` (`default` + optional theme arrow/pointer override).
pub fn resolve_cursor_sprite_entries(theme: &str) -> Vec<ResolvedCursorSprite> {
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
                countdown_sec: 3,
                recordings_dir: Some("D:\\Captures".into()),
            },
            ..Default::default()
        };
        save_persisted_settings(&dir, &settings).unwrap();
        let loaded = load_persisted_settings(&dir);
        assert_eq!(loaded.recording_prefs, settings.recording_prefs);

        let _ = std::fs::remove_dir_all(&dir);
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
        assert_eq!(APP_VERSION, "2.5.0");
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
        let mut s = PersistedNativeSettings::default();
        s.recordings_dir = Some(custom_b.to_string_lossy().into_owned());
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
}
