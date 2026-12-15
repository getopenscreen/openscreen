//! In-process loopback HTTP/JSON-RPC controller wrapping `openscreen-mcp`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use openscreen_core::document::{
    AxcutDocument, InsertedSpeechMode, InsertedWebcamMode,
};
use openscreen_core::secrets::{
    McpSettings, SecretStore, SecretString, DEFAULT_MCP_PORT, MCP_TOKEN_FILE,
};
use openscreen_core::store::{next_unique_id, ProjectStore};
use openscreen_mcp::http::McpHttpServer;
use openscreen_mcp::tools::{McpInsertSpeechOutcome, McpInsertSpeechRequest, McpSpeechBackend};
use openscreen_mcp::McpServer;

const VAULT_MCP_TOKEN_ACCOUNT: &str = "openscreen.mcp.token";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpRuntimeStatus {
    pub running: bool,
    pub enabled: bool,
    pub allow_edits: bool,
    pub port: u16,
    pub url: String,
    pub token: String,
    pub error: Option<String>,
}

impl Default for McpRuntimeStatus {
    fn default() -> Self {
        Self {
            running: false,
            enabled: false,
            allow_edits: false,
            port: DEFAULT_MCP_PORT,
            url: format!("http://127.0.0.1:{DEFAULT_MCP_PORT}/mcp"),
            token: String::new(),
            error: None,
        }
    }
}

pub fn claude_code_command(url: &str, token: &str) -> String {
    format!(
        "claude mcp add --transport http openscreen {url} --header \"Authorization: Bearer {token}\""
    )
}

pub fn codex_command(url: &str) -> String {
    format!("codex mcp add openscreen --url {url} --bearer-token-env-var OPENSCREEN_MCP_TOKEN")
}

pub fn generate_secure_token() -> String {
    let mut bytes = [0u8; 24];
    fill_entropy(&mut bytes);
    let mut out = String::with_capacity(48);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn fill_entropy(buf: &mut [u8]) {
    #[cfg(windows)]
    {
        #[link(name = "bcrypt")]
        extern "system" {
            fn BCryptGenRandom(
                h_algorithm: *mut std::ffi::c_void,
                pb_buffer: *mut u8,
                cb_buffer: u32,
                dw_flags: u32,
            ) -> i32;
        }
        const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status == 0 {
            return;
        }
    }
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut f) = fs::File::open("/dev/urandom") {
            if f.read_exact(buf).is_ok() {
                return;
            }
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0) as u64;
    let pid = std::process::id() as u64;
    let mut state = nanos ^ pid.rotate_left(17) ^ 0x9E37_79B9_7F4A_7C15;
    for b in buf.iter_mut() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *b = (state & 0xff) as u8;
    }
}

pub fn load_or_create_mcp_token(vault: &dyn SecretStore, config_dir: &Path) -> String {
    if let Ok(Some(sec)) = vault.get_secret(VAULT_MCP_TOKEN_ACCOUNT) {
        let s = sec.expose().trim().to_owned();
        if !s.is_empty() {
            return s;
        }
    }
    let token_path = config_dir.join(MCP_TOKEN_FILE);
    if let Ok(raw) = fs::read_to_string(&token_path) {
        let s = raw.trim().to_owned();
        if !s.is_empty() {
            if let Err(err) =
                vault.set_secret(VAULT_MCP_TOKEN_ACCOUNT, &SecretString::new(s.clone()))
            {
                eprintln!("[mcp_runtime] vault set_secret failed: {err:#}");
            }
            return s;
        }
    }
    let fresh = generate_secure_token();
    store_mcp_token(vault, config_dir, &fresh);
    fresh
}

pub fn regenerate_mcp_token(vault: &dyn SecretStore, config_dir: &Path) -> String {
    let fresh = generate_secure_token();
    store_mcp_token(vault, config_dir, &fresh);
    fresh
}

fn store_mcp_token(vault: &dyn SecretStore, config_dir: &Path, token: &str) {
    if let Err(err) = vault.set_secret(
        VAULT_MCP_TOKEN_ACCOUNT,
        &SecretString::new(token.to_owned()),
    ) {
        eprintln!("[mcp_runtime] vault set_secret failed: {err:#}");
    }
    if let Err(err) = fs::create_dir_all(config_dir) {
        eprintln!("[mcp_runtime] create config dir failed: {err}");
    } else if let Err(err) = fs::write(config_dir.join(MCP_TOKEN_FILE), token.as_bytes()) {
        eprintln!("[mcp_runtime] write mcp token file failed: {err}");
    }
}

struct AppMcpSpeechBackend {
    config_dir: PathBuf,
    vault: Option<Arc<dyn SecretStore + Send + Sync>>,
}

impl AppMcpSpeechBackend {
    fn resolve_key(&self, provider_id: &str) -> Option<String> {
        if let Some(v) = self.vault.as_ref() {
            if let Ok((Some(sec), _)) =
                crate::settings_store::resolve_tts_api_key(v.as_ref(), provider_id)
            {
                return Some(sec.expose().to_owned());
            }
            return None;
        }
        let env_keys: &[&str] = match provider_id {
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
        for k in env_keys {
            if let Ok(v) = std::env::var(k) {
                if !v.trim().is_empty() {
                    return Some(v);
                }
            }
        }
        None
    }
}

impl McpSpeechBackend for AppMcpSpeechBackend {
    fn provider_configured(&self, provider_id: &str) -> bool {
        match provider_id {
            "kokoro" | "piper" => crate::settings_store::probe_local_tts_runtime(provider_id).0,
            _ => self.resolve_key(provider_id).is_some(),
        }
    }

    fn provider_enabled(&self, provider_id: &str) -> bool {
        crate::settings_store::is_tts_provider_enabled(provider_id)
    }

    fn insert_speech_into_doc(
        &self,
        doc: &mut AxcutDocument,
        req: &McpInsertSpeechRequest,
    ) -> anyhow::Result<McpInsertSpeechOutcome> {
        let mode = if req.subtitle_only {
            InsertedSpeechMode::SubtitleOnly
        } else {
            InsertedSpeechMode::Voice
        };
        let side = if req.side == "before" {
            crate::transcript_ops::InsertSpeechSide::Before
        } else {
            crate::transcript_ops::InsertSpeechSide::After
        };
        let words = crate::transcript_ops::build_transcript_words(doc, "recording");
        let anchor = req
            .anchor_word_id
            .as_deref()
            .and_then(|wid| words.iter().find(|w| w.word_id == wid));
        let (host_asset_id, cut_src) = if let Some(w) = anchor {
            let s = match side {
                crate::transcript_ops::InsertSpeechSide::Before => w.start_sec,
                crate::transcript_ops::InsertSpeechSide::After => w.end_sec,
            };
            (Some(w.asset_id.clone()), s)
        } else if let Some(c) = doc.timeline.clips.iter().rev().find(|c| !c.is_synth_speech()) {
            (Some(c.asset_id.clone()), c.resolved_source_end_sec())
        } else {
            (req.asset_id.clone(), 0.0)
        };

        let host_asset = host_asset_id
            .as_deref()
            .and_then(|aid| doc.assets.iter().find(|a| a.id == aid))
            .cloned();
        let host_path = host_asset
            .as_ref()
            .map(|a| PathBuf::from(&a.original_path));

        let requested_voice = req.voice.clone().unwrap_or_else(|| {
            crate::settings_store::default_voice_for_tts_provider(&req.provider).to_owned()
        });
        let mut voice_id = requested_voice.clone();
        let mut persisted_settings =
            crate::settings_store::load_persisted_settings(&self.config_dir);
        let fal_voice_model = persisted_settings.tts_audio_config.fal_voice_model.clone();
        let fal_video_model = persisted_settings.tts_audio_config.fal_video_model.clone();
        let fal_video_resolution = persisted_settings
            .tts_audio_config
            .fal_video_resolution
            .clone();
        let fal_lipsync_mode = persisted_settings.tts_audio_config.fal_lipsync_mode.clone();
        let (audio_wav, dur_sec) = if req.subtitle_only {
            let est = ((req.text.split_whitespace().count() as f64) * 0.42).clamp(1.2, 12.0);
            (None, est)
        } else {
            let api_key = match req.provider.as_str() {
                "kokoro" | "piper" => String::new(),
                p => self.resolve_key(p).ok_or_else(|| {
                    anyhow::anyhow!("API key for `{p}` is not configured in env or OS vault")
                })?,
            };
            if req.provider == "fal"
                && voice_id == crate::settings_store::AUTO_CLONE_VOICE_ID
                && crate::settings_store::fal_voice_model_uses_cloning(&fal_voice_model)
            {
                let cached_fal = match fal_voice_model.as_str() {
                    "minimax-2.8-hd" => persisted_settings
                        .tts_audio_config
                        .fal_minimax_voice_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                    "qwen3-tts-1.7b" => doc
                        .legacy_editor
                        .as_ref()
                        .and_then(|v| v.get("falQwenSpeakerEmbeddingUrl"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                    "chatterbox-multilingual" => doc
                        .legacy_editor
                        .as_ref()
                        .and_then(|v| v.get("falChatterboxRefAudioUrl"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                    _ => None,
                };
                if let Some(cid) = cached_fal {
                    voice_id = cid;
                } else if let Some(media) = host_path.as_deref().filter(|p| p.is_file()) {
                    let first_speech_sec = words
                        .iter()
                        .find(|w| !w.trimmed)
                        .map(|w| w.start_sec)
                        .unwrap_or(0.0);
                    let ref_text: String = words
                        .iter()
                        .filter(|w| !w.trimmed && w.start_sec <= first_speech_sec + 35.0)
                        .map(|w| w.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let tmp_wav = self
                        .config_dir
                        .join("tts_cache")
                        .join(format!("{}.wav", next_unique_id("mcp_fal_clone")));
                    let cancel = AtomicBool::new(false);
                    let cloned = crate::settings_store::extract_voice_clone_sample_wav(
                        media,
                        &tmp_wav,
                        first_speech_sec,
                        35.0,
                    )
                    .and_then(|_| {
                        crate::settings_store::fal_clone_voice_from_recording(
                            &api_key,
                            &fal_voice_model,
                            &tmp_wav,
                            (!ref_text.trim().is_empty()).then_some(ref_text.as_str()),
                            &cancel,
                            &mut |_| {},
                        )
                    });
                    let _ = fs::remove_file(&tmp_wav);
                    let cloned_ref = cloned?;
                    voice_id = cloned_ref.clone();
                    match fal_voice_model.as_str() {
                        "minimax-2.8-hd" => {
                            persisted_settings.tts_audio_config.fal_minimax_voice_id =
                                Some(cloned_ref);
                            let _ = crate::settings_store::save_persisted_settings(
                                &self.config_dir,
                                &persisted_settings,
                            );
                        }
                        "qwen3-tts-1.7b" => {
                            if !doc
                                .legacy_editor
                                .as_ref()
                                .is_some_and(serde_json::Value::is_object)
                            {
                                doc.legacy_editor = Some(serde_json::json!({}));
                            }
                            if let Some(obj) = doc
                                .legacy_editor
                                .as_mut()
                                .and_then(serde_json::Value::as_object_mut)
                            {
                                obj.insert(
                                    "falQwenSpeakerEmbeddingUrl".into(),
                                    serde_json::Value::String(cloned_ref),
                                );
                            }
                        }
                        "chatterbox-multilingual" => {
                            if !doc
                                .legacy_editor
                                .as_ref()
                                .is_some_and(serde_json::Value::is_object)
                            {
                                doc.legacy_editor = Some(serde_json::json!({}));
                            }
                            if let Some(obj) = doc
                                .legacy_editor
                                .as_mut()
                                .and_then(serde_json::Value::as_object_mut)
                            {
                                obj.insert(
                                    "falChatterboxRefAudioUrl".into(),
                                    serde_json::Value::String(cloned_ref),
                                );
                            }
                        }
                        _ => {}
                    }
                }
            } else if req.provider == "elevenlabs"
                && voice_id == crate::settings_store::AUTO_CLONE_VOICE_ID
            {
                let cached = doc
                    .legacy_editor
                    .as_ref()
                    .and_then(|v| v.get("autoClonedVoiceId"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                if let Some(cid) = cached {
                    voice_id = cid;
                } else {
                    let media = host_path
                        .as_deref()
                        .filter(|p| p.is_file())
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "auto-clone requires a recording media file on disk"
                            )
                        })?;
                    let first_speech_sec = words
                        .iter()
                        .find(|w| !w.trimmed)
                        .map(|w| w.start_sec)
                        .unwrap_or(0.0);
                    let tmp_wav = self
                        .config_dir
                        .join("tts_cache")
                        .join(format!("{}.wav", next_unique_id("mcp_clone_sample")));
                    let clone_name = format!(
                        "OpenScreen — {}",
                        if doc.project.title.trim().is_empty() {
                            "Recording"
                        } else {
                            doc.project.title.trim()
                        }
                    );
                    let cloned = crate::settings_store::extract_voice_clone_sample_wav(
                        media,
                        &tmp_wav,
                        first_speech_sec,
                        40.0,
                    )
                    .and_then(|_| {
                        crate::settings_store::clone_elevenlabs_voice(
                            &api_key,
                            &clone_name,
                            &tmp_wav,
                        )
                    });
                    let _ = fs::remove_file(&tmp_wav);
                    let cloned_opt = cloned?;
                    voice_id = cloned_opt.voice_id.clone();
                    if !doc
                        .legacy_editor
                        .as_ref()
                        .is_some_and(serde_json::Value::is_object)
                    {
                        doc.legacy_editor = Some(serde_json::json!({}));
                    }
                    if let Some(obj) = doc
                        .legacy_editor
                        .as_mut()
                        .and_then(serde_json::Value::as_object_mut)
                    {
                        obj.insert(
                            "autoClonedVoiceId".into(),
                            serde_json::Value::String(voice_id.clone()),
                        );
                    }
                }
            }
            let persisted_model = if req.provider == "fal" {
                fal_voice_model.as_str()
            } else {
                persisted_settings.tts_audio_config.elevenlabs_model_id.as_str()
            };
            let out = crate::settings_store::synthesize_tts_take_with_model(
                &self.config_dir,
                &req.provider,
                &voice_id,
                &req.text,
                &api_key,
                Some(persisted_model),
            )?;
            (Some(out.file_path), out.duration_sec.max(0.35))
        };
        let (w, h, fps) = host_asset
            .as_ref()
            .and_then(|a| a.video.as_ref())
            .map(|v| (v.width.max(320), v.height.max(180), v.fps.clamp(15.0, 60.0)))
            .unwrap_or((1920, 1080, 30.0));

        let clip_mp4 = self
            .config_dir
            .join("tts_cache")
            .join(format!("{}.mp4", next_unique_id("mcp_synth")));
        let clip_media_path = if crate::settings_store::build_freeze_frame_extension_clip(
            host_path.as_deref(),
            cut_src,
            audio_wav.as_deref(),
            dur_sec,
            w,
            h,
            fps,
            &clip_mp4,
        )
        .is_ok()
        {
            Some(clip_mp4.to_string_lossy().into_owned())
        } else {
            None
        };

        let mut webcam_mode = InsertedWebcamMode::HideWebcam;
        let mut animated_webcam_path: Option<String> = None;
        let mut fallback_notice: Option<String> = None;

        if req.animate_webcam_pip {
            if let Some(cam) = host_asset
                .as_ref()
                .and_then(|a| a.camera_track.as_ref())
                .filter(|c| c.visible && !c.source_path.is_empty())
            {
                let api_key = self.resolve_key(&req.provider).unwrap_or_default();
                let cancel = AtomicBool::new(false);
                match crate::settings_store::generate_webcam_continuity_clip_with_options(
                    &self.config_dir,
                    &req.provider,
                    &api_key,
                    &req.text,
                    Path::new(&cam.source_path),
                    cut_src,
                    audio_wav.as_deref(),
                    dur_sec,
                    cam.width.unwrap_or(1280),
                    cam.height.unwrap_or(720),
                    fps,
                    (req.provider == "fal").then_some(fal_video_model.as_str()),
                    (req.provider == "fal").then_some(fal_video_resolution.as_str()),
                    (req.provider == "fal").then_some(fal_lipsync_mode.as_str()),
                    &cancel,
                )? {
                    crate::settings_store::ContinuityVideoOutcome::Ready {
                        webcam_mp4_path,
                        ..
                    } => {
                        webcam_mode = InsertedWebcamMode::AnimatePip;
                        animated_webcam_path =
                            Some(webcam_mp4_path.to_string_lossy().into_owned());
                    }
                    crate::settings_store::ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason,
                    } => {
                        fallback_notice = Some(reason);
                    }
                }
            } else {
                fallback_notice = Some("Host clip has no webcam track — using HideWebcam".into());
            }
        }

        let audio_str = audio_wav.as_ref().map(|p| p.to_string_lossy().into_owned());
        let outcome = crate::transcript_ops::splice_inserted_speech_clip(
            doc,
            crate::transcript_ops::SpliceInsertedSpeechInput {
                text: req.text.clone(),
                provider: req.provider.clone(),
                voice_id,
                mode,
                webcam_mode,
                clip_media_path: clip_media_path.clone().unwrap_or_default(),
                audio_path: audio_str.clone(),
                animated_webcam_path,
                duration_sec: dur_sec,
                host_asset_id,
                anchor_word_id: req.anchor_word_id.clone(),
                side,
                caption_lane: "recording".into(),
                language: "en".into(),
            },
        )?;

        Ok(McpInsertSpeechOutcome {
            clip_id: outcome.clip_id,
            asset_id: outcome.asset_id,
            word_ids: outcome.word_ids,
            audio_path: audio_str,
            video_path: clip_media_path,
            duration_sec: outcome.duration_sec,
            provider: req.provider.clone(),
            webcam_mode: match webcam_mode {
                InsertedWebcamMode::HideWebcam => "hide-webcam".into(),
                InsertedWebcamMode::AnimatePip => "animate-pip".into(),
            },
            fallback_notice,
        })
    }
}

pub struct McpRuntimeController {
    projects_dir: PathBuf,
    config_dir: PathBuf,
    vault: Option<Arc<dyn SecretStore + Send + Sync>>,
    shutdown: Option<Arc<AtomicBool>>,
    thread: Option<JoinHandle<()>>,
    status: McpRuntimeStatus,
}

impl McpRuntimeController {
    pub fn new(projects_dir: PathBuf) -> Self {
        Self {
            projects_dir,
            config_dir: crate::settings_store::default_app_config_dir(),
            vault: None,
            shutdown: None,
            thread: None,
            status: McpRuntimeStatus::default(),
        }
    }

    pub fn set_speech_runtime(
        &mut self,
        config_dir: PathBuf,
        vault: Arc<dyn SecretStore + Send + Sync>,
    ) {
        self.config_dir = config_dir;
        self.vault = Some(vault);
    }

    pub fn set_projects_dir(&mut self, projects_dir: PathBuf) {
        self.projects_dir = projects_dir;
    }

    pub fn status(&self) -> &McpRuntimeStatus {
        &self.status
    }

    pub fn stop(&mut self) {
        if let Some(flag) = self.shutdown.take() {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        self.status.running = false;
    }

    pub fn apply_settings(&mut self, settings: &McpSettings, token: &str) -> McpRuntimeStatus {
        self.stop();
        let active_token = if token.trim().is_empty() {
            generate_secure_token()
        } else {
            token.trim().to_owned()
        };
        let requested_port = if settings.port == 0 {
            0
        } else {
            settings.port.max(1024)
        };
        self.status.enabled = settings.enabled;
        self.status.allow_edits = settings.allow_edits;
        self.status.port = requested_port;
        self.status.url = format!("http://127.0.0.1:{requested_port}/mcp");
        self.status.token = active_token.clone();
        self.status.error = None;

        if !settings.enabled {
            return self.status.clone();
        }

        let store = ProjectStore::new(&self.projects_dir);
        let mut srv = McpServer::new(store, settings.allow_edits);
        srv.ctx.speech_backend = Some(Arc::new(AppMcpSpeechBackend {
            config_dir: self.config_dir.clone(),
            vault: self.vault.clone(),
        }));
        let server = Arc::new(srv);
        match McpHttpServer::bind(requested_port, active_token, server) {
            Ok(http) => {
                let bound_port = http.port();
                let flag = http.shutdown_handle();
                self.status.port = bound_port;
                self.status.url = format!("http://127.0.0.1:{bound_port}/mcp");
                self.status.running = true;
                self.status.error = None;
                self.shutdown = Some(flag);
                match std::thread::Builder::new()
                    .name("openscreen-mcp-http".to_owned())
                    .spawn(move || {
                        if let Err(err) = http.run() {
                            eprintln!("[mcp-runtime] HTTP loop stopped: {err:#}");
                        }
                    }) {
                    Ok(h) => {
                        self.thread = Some(h);
                    }
                    Err(err) => {
                        self.status.running = false;
                        self.status.error = Some(format!("Failed to spawn MCP thread: {err}"));
                    }
                }
            }
            Err(err) => {
                self.status.running = false;
                self.status.error = Some(format!("{err}"));
            }
        }
        self.status.clone()
    }
}

impl Drop for McpRuntimeController {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn mask_token(token: &str) -> &'static str {
    if token.is_empty() {
        "Not generated"
    } else {
        "••••••••"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::secrets::InMemorySecretStore;
    use openscreen_core::store::next_unique_id;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    #[test]
    fn mcp_runtime_binds_serves_bearer_protected_jsonrpc_and_stops() {
        let dir = std::env::temp_dir().join(format!("os_mcp_rt_{}", next_unique_id("t")));
        fs::create_dir_all(&dir).unwrap();
        let vault = InMemorySecretStore::new();
        let token = load_or_create_mcp_token(&vault, &dir);
        assert_eq!(token.len(), 48);

        let mut ctrl = McpRuntimeController::new(dir.join("projects"));
        let status = ctrl.apply_settings(
            &McpSettings {
                enabled: true,
                port: 0,
                allow_edits: true,
            },
            &token,
        );
        assert!(status.running, "MCP server must run: {:?}", status.error);
        assert_ne!(status.port, 0);

        // Unauthorized call -> 401
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
        let mut s1 = TcpStream::connect(("127.0.0.1", status.port)).unwrap();
        let req1 = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: {}\r\n\r\n{}",
            status.port,
            body.len(),
            body
        );
        s1.write_all(req1.as_bytes()).unwrap();
        let mut resp1 = String::new();
        let _ = s1.read_to_string(&mut resp1);
        assert!(resp1.contains("401 Unauthorized"), "got {resp1}");

        // Authorized call -> 200 OK with protocolVersion
        let mut s2 = TcpStream::connect(("127.0.0.1", status.port)).unwrap();
        let req2 = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{}",
            status.port,
            token,
            body.len(),
            body
        );
        s2.write_all(req2.as_bytes()).unwrap();
        let mut resp2 = String::new();
        let _ = s2.read_to_string(&mut resp2);
        assert!(resp2.contains("200 OK"), "got {resp2}");
        assert!(resp2.contains("openscreen-mcp"), "got {resp2}");

        ctrl.stop();
        assert!(!ctrl.status().running);
        let _ = fs::remove_dir_all(&dir);
    }
}
