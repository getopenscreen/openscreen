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
use openscreen_core::stt::resolve_model_paths;

pub const TTS_CONFIG_FILE: &str = "tts-config.json";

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
        let headers = [
            ("Accept", "application/vnd.github+json"),
            ("User-Agent", "OpenScreen-Native/2.5.0"),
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

fn default_camera_quality() -> String {
    "1080p".to_string()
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
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(default_camera_quality),
                editable_cursor: parsed.editable_cursor.unwrap_or(true),
                auto_zoom: parsed.auto_zoom.unwrap_or(true),
                hide_desktop_icons: parsed.hide_desktop_icons,
                countdown_sec: parsed.rec_countdown_sec,
                recordings_dir: parsed.recordings_dir,
            };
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
            recordings_dir: rec_dir,
            rec_countdown_sec: countdown,
            system_audio: settings.recording_prefs.system_audio,
            mic_enabled: settings.recording_prefs.mic_enabled,
            camera_enabled: settings.recording_prefs.camera_enabled,
            mic_device_id: settings.recording_prefs.mic_device_id.clone(),
            cam_device_id: settings.recording_prefs.cam_device_id.clone(),
            camera_quality: Some(settings.recording_prefs.camera_quality.clone()),
            editable_cursor: Some(settings.recording_prefs.editable_cursor),
            auto_zoom: Some(settings.recording_prefs.auto_zoom),
            hide_desktop_icons: settings.recording_prefs.hide_desktop_icons,
        })?,
    )?;
    Ok(())
}

pub fn find_binary_candidate(names: &[&str]) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    let plat_dir = platform_bin_dir();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.to_path_buf());
            dirs.push(dir.join("native"));
            dirs.push(dir.join("../Resources"));
            dirs.push(dir.join("../Resources/native"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.clone());
        dirs.push(cwd.join("electron/native/bin").join(plat_dir));
        dirs.push(cwd.join("../electron/native/bin").join(plat_dir));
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

pub fn probe_stt_runtime(models_dir: &Path) -> SttProbeStatus {
    let server_bin = find_binary_candidate(&["whisper-stt-server.exe", "whisper-stt-server"]);
    let model_paths = resolve_model_paths(models_dir);
    let whisper_model_present = model_paths.whisper_path.is_file();
    let vad_model_present = model_paths.vad_path.is_file();
    let ready = server_bin.is_some() && whisper_model_present;
    let summary = if ready {
        format!(
            "Ready ({}, Whisper model OK)",
            server_bin
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("whisper-stt-server")
        )
    } else if server_bin.is_none() {
        "Missing whisper-stt-server executable".to_string()
    } else {
        format!("Missing model: {}", model_paths.whisper_path.display())
    };
    SttProbeStatus {
        server_bin,
        whisper_model_present,
        vad_model_present,
        ready,
        summary,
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
        assert_eq!(legacy.recording_prefs.camera_quality, "1080p");
        assert!(!legacy.recording_prefs.mic_enabled);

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
}
