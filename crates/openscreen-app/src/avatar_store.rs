//! Single personal Avatar Studio SSOT (`config_dir/avatar/`) and `fal.ai` Pipeline B
//! (From-Scratch Image-to-Video talking presenter) generation service.
//!
//! Pure-Rust and cross-platform (Windows, macOS, Linux):
//! - Persists one personal avatar (`portrait.*`, `voice_sample.wav`, optional `video_sample.mp4`,
//!   `profile.json` + cached voice clones across projects).
//! - Default quality model: `OmniHuman v1.5` (`1080p`), with `Kling Avatar v2 Pro` & `Creatify Aurora`.
//! - Shared identically by the native Avatar Studio UI tab and the MCP tools (`getAvatarStatus`,
//!   `configureAvatar`, `generateAvatarClip`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use openscreen_core::store::next_unique_id;

use crate::settings_store::{
    build_fal_avatar_video_payload_with_prompt, extract_exact_audio_slice_wav,
    fal_avatar_model_endpoint, fal_clone_voice_from_recording, fal_normalize_avatar_model,
    fal_normalize_video_resolution, fal_queue_run, fal_upload_bytes, fal_voice_model_uses_cloning,
    http_request_bytes, measure_wav_duration_sec, synthesize_tts_take_with_options,
    transcode_audio_to_wav_48k, DEFAULT_FAL_AVATAR_MODEL_ID, DEFAULT_FAL_AVATAR_RESOLUTION,
    DEFAULT_FAL_VOICE_MODEL_ID,
};

/// Guided ~15-second capture prompt shown in the Avatar Studio (English).
pub const AVATAR_CAPTURE_SCRIPT_EN: &str =
    "Hi, I'm recording my personal avatar in OpenScreen. I can now narrate product demos, intros, and walkthroughs naturally in my own voice.";

/// Guided ~15-second capture prompt shown in the Avatar Studio (French).
pub const AVATAR_CAPTURE_SCRIPT_FR: &str =
    "Bonjour, j'enregistre mon avatar personnel dans OpenScreen. Je peux désormais présenter mes démos, introductions et tutoriels naturellement avec ma propre voix.";

/// Recommended guided capture duration (seconds) so MiniMax (>=10s), Qwen3, and Chatterbox all
/// receive a rich, clean vocal sample without needing audio looping.
pub const AVATAR_CAPTURE_TARGET_SEC: f32 = 15.0;

pub fn avatar_capture_script_for_locale(locale: &str) -> &'static str {
    if locale.to_ascii_lowercase().starts_with("fr") {
        AVATAR_CAPTURE_SCRIPT_FR
    } else {
        AVATAR_CAPTURE_SCRIPT_EN
    }
}

fn default_avatar_model() -> String {
    DEFAULT_FAL_AVATAR_MODEL_ID.to_owned()
}

fn default_avatar_resolution() -> String {
    DEFAULT_FAL_AVATAR_RESOLUTION.to_owned()
}

/// Persisted SSOT for the user's single personal Avatar (`config_dir/avatar/profile.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AvatarProfile {
    #[serde(default)]
    pub portrait_path: Option<String>,
    #[serde(default)]
    pub voice_sample_path: Option<String>,
    #[serde(default)]
    pub voice_transcript: String,
    #[serde(default)]
    pub voice_duration_sec: Option<f64>,
    #[serde(default)]
    pub video_sample_path: Option<String>,
    #[serde(default = "default_avatar_model")]
    pub avatar_model: String,
    #[serde(default = "default_avatar_resolution")]
    pub avatar_resolution: String,
    #[serde(default)]
    pub style_prompt: String,
    #[serde(default)]
    pub fal_minimax_voice_id: Option<String>,
    #[serde(default)]
    pub fal_qwen_embedding_url: Option<String>,
    #[serde(default)]
    pub fal_chatterbox_ref_url: Option<String>,
    #[serde(default)]
    pub updated_at_epoch_sec: u64,
}

impl Default for AvatarProfile {
    fn default() -> Self {
        Self {
            portrait_path: None,
            voice_sample_path: None,
            voice_transcript: String::new(),
            voice_duration_sec: None,
            video_sample_path: None,
            avatar_model: default_avatar_model(),
            avatar_resolution: default_avatar_resolution(),
            style_prompt: String::new(),
            fal_minimax_voice_id: None,
            fal_qwen_embedding_url: None,
            fal_chatterbox_ref_url: None,
            updated_at_epoch_sec: 0,
        }
    }
}

impl AvatarProfile {
    pub fn has_portrait(&self) -> bool {
        self.portrait_path
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .is_some_and(|p| Path::new(p).is_file())
    }

    pub fn has_voice_sample(&self) -> bool {
        self.voice_sample_path
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .is_some_and(|p| Path::new(p).is_file())
    }

    pub fn has_video_sample(&self) -> bool {
        self.video_sample_path
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .is_some_and(|p| Path::new(p).is_file())
    }

    /// True once at least a portrait exists (sufficient for from-scratch generation:
    /// uses cloned voice if `voice_sample_path` exists, or preset ElevenLabs v4 Turbo otherwise).
    pub fn ready_for_generation(&self) -> bool {
        self.has_portrait()
    }

    pub fn ready_with_cloned_voice(&self) -> bool {
        self.has_portrait() && self.has_voice_sample()
    }

    pub fn clear_voice_clone_caches(&mut self) {
        self.fal_minimax_voice_id = None;
        self.fal_qwen_embedding_url = None;
        self.fal_chatterbox_ref_url = None;
    }

    pub fn cached_voice_clone_for(&self, fal_voice_model: &str) -> Option<&str> {
        match fal_voice_model {
            "minimax-2.8-hd" => self.fal_minimax_voice_id.as_deref(),
            "qwen3-tts-1.7b" => self.fal_qwen_embedding_url.as_deref(),
            "chatterbox-multilingual" => self.fal_chatterbox_ref_url.as_deref(),
            _ => None,
        }
        .map(str::trim)
        .filter(|s| !s.is_empty())
    }

    pub fn set_cached_voice_clone(&mut self, fal_voice_model: &str, value: String) {
        match fal_voice_model {
            "minimax-2.8-hd" => self.fal_minimax_voice_id = Some(value),
            "qwen3-tts-1.7b" => self.fal_qwen_embedding_url = Some(value),
            "chatterbox-multilingual" => self.fal_chatterbox_ref_url = Some(value),
            _ => {}
        }
    }
}

pub fn avatar_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("avatar")
}

pub fn avatar_profile_path(config_dir: &Path) -> PathBuf {
    avatar_dir(config_dir).join("profile.json")
}

fn now_epoch_sec() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn load_avatar_profile(config_dir: &Path) -> AvatarProfile {
    let path = avatar_profile_path(config_dir);
    let mut prof: AvatarProfile = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    prof.avatar_model = fal_normalize_avatar_model(&prof.avatar_model).to_owned();
    prof.avatar_resolution = fal_normalize_video_resolution(&prof.avatar_resolution).to_owned();
    // Auto-heal stale references if a file was deleted manually from disk.
    if prof
        .portrait_path
        .as_deref()
        .is_some_and(|p| !Path::new(p).is_file())
    {
        prof.portrait_path = None;
    }
    if prof
        .voice_sample_path
        .as_deref()
        .is_some_and(|p| !Path::new(p).is_file())
    {
        prof.voice_sample_path = None;
        prof.voice_duration_sec = None;
    }
    if prof
        .video_sample_path
        .as_deref()
        .is_some_and(|p| !Path::new(p).is_file())
    {
        prof.video_sample_path = None;
    }
    prof
}

pub fn save_avatar_profile(config_dir: &Path, profile: &AvatarProfile) -> Result<()> {
    let dir = avatar_dir(config_dir);
    fs::create_dir_all(&dir)?;
    let mut normalized = profile.clone();
    normalized.avatar_model = fal_normalize_avatar_model(&normalized.avatar_model).to_owned();
    normalized.avatar_resolution =
        fal_normalize_video_resolution(&normalized.avatar_resolution).to_owned();
    normalized.updated_at_epoch_sec = now_epoch_sec();
    let json = serde_json::to_string_pretty(&normalized)?;
    let dst = avatar_profile_path(config_dir);
    let tmp = dst.with_extension("json.tmp");
    fs::write(&tmp, json.as_bytes())?;
    fs::rename(&tmp, &dst)?;
    Ok(())
}

pub fn clear_avatar_profile(config_dir: &Path) -> Result<AvatarProfile> {
    let dir = avatar_dir(config_dir);
    if dir.exists() {
        let _ = fs::remove_dir_all(&dir);
    }
    let fresh = AvatarProfile::default();
    save_avatar_profile(config_dir, &fresh)?;
    Ok(fresh)
}

fn detect_image_ext_and_mime(path: &Path, bytes: &[u8]) -> Result<(&'static str, &'static str)> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Ok(("png", "image/png"));
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Ok(("jpg", "image/jpeg"));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Ok(("webp", "image/webp"));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => Ok(("png", "image/png")),
        "jpg" | "jpeg" => Ok(("jpg", "image/jpeg")),
        "webp" => Ok(("webp", "image/webp")),
        _ => bail!("Portrait image must be a PNG, JPG, or WebP file"),
    }
}

fn remove_previous_portraits(dir: &Path, keep_name: &str) {
    for name in ["portrait.png", "portrait.jpg", "portrait.webp"] {
        if name != keep_name {
            let p = dir.join(name);
            if p.exists() {
                let _ = fs::remove_file(p);
            }
        }
    }
}

/// Import a user-supplied portrait image (`PNG`, `JPG`, `WebP`) into `config_dir/avatar/`.
pub fn import_avatar_portrait(config_dir: &Path, src_path: &Path) -> Result<AvatarProfile> {
    if !src_path.is_file() {
        bail!("Portrait image not found: {}", src_path.display());
    }
    let bytes = fs::read(src_path)
        .with_context(|| format!("failed to read portrait {}", src_path.display()))?;
    if bytes.len() < 16 {
        bail!("Portrait image is empty or corrupted");
    }
    let (ext, _) = detect_image_ext_and_mime(src_path, &bytes)?;
    let dir = avatar_dir(config_dir);
    fs::create_dir_all(&dir)?;
    let dst_name = format!("portrait.{ext}");
    let dst = dir.join(&dst_name);
    fs::write(&dst, &bytes)?;
    remove_previous_portraits(&dir, &dst_name);

    let mut profile = load_avatar_profile(config_dir);
    profile.portrait_path = Some(dst.to_string_lossy().into_owned());
    save_avatar_profile(config_dir, &profile)?;
    Ok(profile)
}

/// Import a user-supplied voice recording (`WAV`, `MP3`, `M4A`, `OGG`, `MP4`, etc.) as the
/// personal avatar's voice sample (`config_dir/avatar/voice_sample.wav`) and clear stale clones.
pub fn import_avatar_voice_sample(
    config_dir: &Path,
    src_audio_path: &Path,
    transcript: Option<&str>,
) -> Result<AvatarProfile> {
    if !src_audio_path.is_file() {
        bail!("Voice sample not found: {}", src_audio_path.display());
    }
    let dir = avatar_dir(config_dir);
    fs::create_dir_all(&dir)?;
    let dst_wav = dir.join("voice_sample.wav");

    let raw = fs::read(src_audio_path)
        .with_context(|| format!("failed to read voice sample {}", src_audio_path.display()))?;
    let dur_sec = if let Some(wav_dur) = measure_wav_duration_sec(&raw) {
        if src_audio_path != dst_wav {
            fs::write(&dst_wav, &raw)?;
        }
        wav_dur
    } else {
        transcode_audio_to_wav_48k(src_audio_path, &dst_wav)
            .context("Failed to convert voice sample to WAV (requires FFmpeg)")?
    };
    if dur_sec < 1.0 {
        bail!("Voice sample is too short ({dur_sec:.1}s) — provide at least 3–15 seconds of clear speech");
    }

    let mut profile = load_avatar_profile(config_dir);
    profile.voice_sample_path = Some(dst_wav.to_string_lossy().into_owned());
    profile.voice_duration_sec = Some(dur_sec);
    if let Some(tx) = transcript {
        profile.voice_transcript = tx.trim().to_owned();
    }
    profile.clear_voice_clone_caches();
    save_avatar_profile(config_dir, &profile)?;
    Ok(profile)
}

/// Save a guided 15-second capture bundle (`portrait.png` + `voice_sample.wav` + transcript +
/// optional `video_sample.mp4`) atomically into `config_dir/avatar/`.
pub fn save_avatar_capture_bundle(
    config_dir: &Path,
    portrait_png_bytes: Option<&[u8]>,
    wav_path: &Path,
    transcript: &str,
    video_sample_path: Option<&Path>,
) -> Result<AvatarProfile> {
    let dir = avatar_dir(config_dir);
    fs::create_dir_all(&dir)?;
    let mut profile = load_avatar_profile(config_dir);

    if let Some(png) = portrait_png_bytes.filter(|b| b.len() >= 16) {
        let dst_png = dir.join("portrait.png");
        fs::write(&dst_png, png)?;
        remove_previous_portraits(&dir, "portrait.png");
        profile.portrait_path = Some(dst_png.to_string_lossy().into_owned());
    }

    if wav_path.is_file() {
        let dst_wav = dir.join("voice_sample.wav");
        if wav_path != dst_wav {
            fs::copy(wav_path, &dst_wav)?;
        }
        let bytes = fs::read(&dst_wav)?;
        profile.voice_duration_sec = measure_wav_duration_sec(&bytes);
        profile.voice_sample_path = Some(dst_wav.to_string_lossy().into_owned());
        profile.voice_transcript = transcript.trim().to_owned();
        profile.clear_voice_clone_caches();
    }

    if let Some(vp) = video_sample_path.filter(|p| p.is_file()) {
        let dst_mp4 = dir.join("video_sample.mp4");
        if vp != dst_mp4 {
            fs::copy(vp, &dst_mp4)?;
        }
        profile.video_sample_path = Some(dst_mp4.to_string_lossy().into_owned());
    }

    save_avatar_profile(config_dir, &profile)?;
    Ok(profile)
}

/// Zero-dependency PNG encoder for BGRA8 webcam frames (`width × height`, top-down) using
/// uncompressed zlib stored blocks (`RFC 1950` + `RFC 1951`) so `openscreen-app` stays free of
/// heavy image-encoding crates.
pub fn encode_bgra_to_png(width: u32, height: u32, bgra: &[u8]) -> Result<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    let expected = w
        .checked_mul(h)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| anyhow::anyhow!("image dimensions overflow"))?;
    if w == 0 || h == 0 || bgra.len() < expected {
        bail!("invalid BGRA buffer ({} bytes for {w}x{h})", bgra.len());
    }

    // Raw PNG scanlines: 1 filter byte (0 = None) + RGB24 per row.
    let row_len = 1 + w * 3;
    let mut raw = Vec::with_capacity(row_len * h);
    for y in 0..h {
        raw.push(0u8);
        let row = &bgra[y * w * 4..(y + 1) * w * 4];
        for px in row.as_chunks::<4>().0 {
            raw.push(px[2]); // R
            raw.push(px[1]); // G
            raw.push(px[0]); // B
        }
    }

    // Zlib stream with stored (non-compressed) DEFLATE blocks (max 65,535 bytes each).
    let mut zlib = Vec::with_capacity(raw.len() + (raw.len() / 65535 + 1) * 5 + 6);
    zlib.push(0x78); // CMF: deflate, 32K window
    zlib.push(0x01); // FLG: no dict, check bits (0x7801 % 31 == 0)
    let mut pos = 0usize;
    while pos < raw.len() {
        let chunk_len = (raw.len() - pos).min(65_535);
        let is_final = pos + chunk_len >= raw.len();
        zlib.push(if is_final { 0x01 } else { 0x00 });
        let len_u16 = chunk_len as u16;
        let nlen_u16 = !len_u16;
        zlib.extend_from_slice(&len_u16.to_le_bytes());
        zlib.extend_from_slice(&nlen_u16.to_le_bytes());
        zlib.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len;
    }
    let adler = adler32(&raw);
    zlib.extend_from_slice(&adler.to_be_bytes());

    let mut out = Vec::with_capacity(zlib.len() + 64);
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(2); // color type 2 = RGB
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    write_png_chunk(&mut out, b"IHDR", &ihdr);
    write_png_chunk(&mut out, b"IDAT", &zlib);
    write_png_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut s1: u32 = 1;
    let mut s2: u32 = 0;
    for &b in data {
        s1 = (s1 + u32::from(b)) % MOD;
        s2 = (s2 + s1) % MOD;
    }
    (s2 << 16) | s1
}

fn crc32_ieee(chunk_type: &[u8; 4], data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in chunk_type.iter().chain(data.iter()) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    let crc = crc32_ieee(chunk_type, data);
    out.extend_from_slice(&crc.to_be_bytes());
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateAvatarClipRequest {
    pub script: String,
    pub voice_model: Option<String>,
    pub avatar_model: Option<String>,
    pub resolution: Option<String>,
    pub prompt: Option<String>,
    pub language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedAvatarClipOutcome {
    pub video_path: PathBuf,
    pub audio_path: PathBuf,
    pub duration_sec: f64,
    pub avatar_model: String,
    pub resolution: String,
    pub voice_model: String,
    pub used_cloned_voice: bool,
}

/// Full atomic Pipeline B (From-Scratch talking presenter) via `fal.ai`:
/// 1. Clones voice from `avatar/voice_sample.wav` if present & not yet cached on `AvatarProfile`
///    (or uses preset ElevenLabs v4 Turbo when the avatar has a portrait only).
/// 2. Synthesizes `script` to WAV.
/// 3. Animates `avatar/portrait.*` with `OmniHuman v1.5` (default), `Kling Avatar v2 Pro`, or
///    `Creatify Aurora`, downloading the resulting presenter MP4 into `config_dir/tts_cache/`.
pub fn generate_from_scratch_avatar_clip(
    config_dir: &Path,
    api_key: &str,
    req: &GenerateAvatarClipRequest,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&str),
) -> Result<GeneratedAvatarClipOutcome> {
    let script = req.script.trim();
    if script.is_empty() {
        bail!("Avatar script text cannot be empty");
    }
    if api_key.trim().is_empty() {
        bail!("Missing fal.ai API key — add your key in AI Settings -> Voice & Lip-Sync");
    }

    let mut profile = load_avatar_profile(config_dir);
    let portrait_path = profile
        .portrait_path
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "My Avatar has no portrait photo yet — open AI Settings -> Avatars to record (15s) or import a photo"
            )
        })?;

    let avatar_model = fal_normalize_avatar_model(
        req.avatar_model
            .as_deref()
            .unwrap_or(&profile.avatar_model),
    )
    .to_owned();
    let requested_res = fal_normalize_video_resolution(
        req.resolution
            .as_deref()
            .unwrap_or(&profile.avatar_resolution),
    )
    .to_owned();
    let lang = req.language.as_deref().unwrap_or("en");

    // Step 1: Choose voice model + clone avatar's own voice if `voice_sample.wav` is present.
    let has_sample = profile.has_voice_sample();
    let voice_model = if has_sample {
        req.voice_model
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_FAL_VOICE_MODEL_ID)
            .to_owned()
    } else {
        // Without a voice sample, fall back cleanly to preset ElevenLabs v4 Turbo on fal.ai.
        let requested = req.voice_model.as_deref().unwrap_or("elevenlabs-v4-turbo");
        if fal_voice_model_uses_cloning(requested) {
            "elevenlabs-v4-turbo".to_owned()
        } else {
            requested.to_owned()
        }
    };

    let mut effective_voice = String::new();
    let mut used_cloned_voice = false;
    if has_sample && fal_voice_model_uses_cloning(&voice_model) {
        if let Some(cached) = profile.cached_voice_clone_for(&voice_model) {
            on_progress("[2/5] Voice ready (cached) · Synthesizing speech…");
            effective_voice = cached.to_owned();
            used_cloned_voice = true;
        } else {
            on_progress("[1/5] Cloning your voice on fal.ai…");
            let sample_path = PathBuf::from(profile.voice_sample_path.as_deref().unwrap());
            let ref_txt = (!profile.voice_transcript.trim().is_empty())
                .then_some(profile.voice_transcript.as_str());
            let cloned = fal_clone_voice_from_recording(
                api_key,
                &voice_model,
                &sample_path,
                ref_txt,
                cancel,
                &mut |p| on_progress(&format!("[1/5] {p}")),
            )?;
            if cancel.load(Ordering::Relaxed) {
                bail!("Avatar generation cancelled");
            }
            profile.set_cached_voice_clone(&voice_model, cloned.clone());
            let _ = save_avatar_profile(config_dir, &profile);
            effective_voice = cloned;
            used_cloned_voice = true;
        }
    }

    if cancel.load(Ordering::Relaxed) {
        bail!("Avatar generation cancelled");
    }

    // Step 2: Synthesize spoken script WAV.
    on_progress("[2/5] Synthesizing speech…");
    let tts_out = synthesize_tts_take_with_options(
        config_dir,
        "fal",
        &effective_voice,
        script,
        api_key,
        Some(&voice_model),
        Some(lang),
        cancel,
    )?;
    let dur_sec = tts_out.duration_sec.max(0.5);

    if cancel.load(Ordering::Relaxed) {
        bail!("Avatar generation cancelled");
    }

    // OmniHuman v1.5 supports up to 30s at 1080p and 60s at 720p; auto-step down safely if > 28s.
    let eff_res = if avatar_model == "omnihuman-v1.5" && requested_res == "1080p" && dur_sec > 28.0 {
        "720p".to_owned()
    } else {
        requested_res
    };

    // Step 3: Upload portrait + audio to fal.ai storage.
    on_progress(&format!(
        "[3/5] Uploading portrait & speech ({dur_sec:.1}s)…"
    ));
    let portrait_bytes = fs::read(&portrait_path)?;
    let (p_ext, p_mime) = detect_image_ext_and_mime(&portrait_path, &portrait_bytes)?;
    let image_url = fal_upload_bytes(api_key, &format!("portrait.{p_ext}"), p_mime, &portrait_bytes)?;
    let audio_bytes = fs::read(&tts_out.file_path)?;
    let audio_url = fal_upload_bytes(api_key, "avatar_speech.wav", "audio/wav", &audio_bytes)?;

    let style_prompt = req
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let p = profile.style_prompt.trim();
            (!p.is_empty()).then_some(p)
        });
    let endpoint = fal_avatar_model_endpoint(&avatar_model);
    let payload = build_fal_avatar_video_payload_with_prompt(
        &image_url,
        &audio_url,
        &eff_res,
        style_prompt,
    );

    // Step 4: Queue & render talking avatar video on fal.ai GPU.
    on_progress(&format!("[4/5] Submitting to fal.ai ({eff_res})…"));
    let val = fal_queue_run(api_key, endpoint, &payload, cancel, &mut |p| {
        on_progress(&format!("[4/5] {p}"))
    })?;
    if cancel.load(Ordering::Relaxed) {
        bail!("Avatar generation cancelled");
    }

    let out_url = val["video"]["url"]
        .as_str()
        .or_else(|| val["video_url"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("fal.ai avatar response missing video.url"))?;

    // Step 5: Download rendered HD MP4 locally.
    on_progress(&format!("[5/5] Downloading {eff_res} avatar video…"));
    let (dl_st, dl_bytes) =
        http_request_bytes("GET", out_url, &[], None, Duration::from_secs(180))?;
    if !(200..300).contains(&dl_st) || dl_bytes.len() < 1024 {
        bail!("Failed to download generated avatar video (HTTP {dl_st})");
    }

    let out_dir = config_dir.join("tts_cache");
    fs::create_dir_all(&out_dir)?;
    let video_path = out_dir.join(format!("{}.mp4", next_unique_id("avatar_clip")));
    fs::write(&video_path, &dl_bytes)?;

    Ok(GeneratedAvatarClipOutcome {
        video_path,
        audio_path: tts_out.file_path,
        duration_sec: dur_sec,
        avatar_model,
        resolution: eff_res,
        voice_model,
        used_cloned_voice,
    })
}

/// Animate the user's personal Avatar portrait directly from an existing clip's real recorded
/// audio track (zero TTS synthesis, sample-aligned to `start_sec` with leading silence preserved).
/// Produces a talking-presenter MP4 ready to attach as `asset.camera_track` (`CameraOverlay`).
#[allow(clippy::too_many_arguments)]
pub fn generate_avatar_from_clip_audio(
    config_dir: &Path,
    api_key: &str,
    source_media: &Path,
    start_sec: f64,
    duration_sec: f64,
    avatar_model_override: Option<&str>,
    resolution_override: Option<&str>,
    prompt_override: Option<&str>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&str),
) -> Result<GeneratedAvatarClipOutcome> {
    if api_key.trim().is_empty() {
        bail!("Missing fal.ai API key — add your key in AI Settings -> Voice & Lip-Sync");
    }
    let profile = load_avatar_profile(config_dir);
    let portrait_path = profile
        .portrait_path
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "My Avatar has no portrait photo yet — open AI Settings -> Avatars to record (15s) or import a photo"
            )
        })?;

    let avatar_model = fal_normalize_avatar_model(
        avatar_model_override.unwrap_or(&profile.avatar_model),
    )
    .to_owned();
    let requested_res = fal_normalize_video_resolution(
        resolution_override.unwrap_or(&profile.avatar_resolution),
    )
    .to_owned();

    on_progress("[1/4] Extracting clip audio…");
    let cache_dir = config_dir.join("tts_cache");
    fs::create_dir_all(&cache_dir)?;
    let wav_path = cache_dir.join(format!("{}.wav", next_unique_id("avatar_clip_audio")));
    let dur_sec = extract_exact_audio_slice_wav(source_media, &wav_path, start_sec, duration_sec)?;
    if cancel.load(Ordering::Relaxed) {
        bail!("Avatar generation cancelled");
    }

    // OmniHuman v1.5 supports up to 30s at 1080p and 60s at 720p; auto-step down safely if > 28s.
    let eff_res = if avatar_model == "omnihuman-v1.5" && requested_res == "1080p" && dur_sec > 28.0 {
        "720p".to_owned()
    } else {
        requested_res
    };

    on_progress(&format!(
        "[2/4] Uploading portrait & audio ({dur_sec:.1}s)…"
    ));
    let portrait_bytes = fs::read(&portrait_path)?;
    let (p_ext, p_mime) = detect_image_ext_and_mime(&portrait_path, &portrait_bytes)?;
    let image_url = fal_upload_bytes(api_key, &format!("portrait.{p_ext}"), p_mime, &portrait_bytes)?;
    let audio_bytes = fs::read(&wav_path)?;
    let audio_url = fal_upload_bytes(api_key, "clip_audio.wav", "audio/wav", &audio_bytes)?;

    let style_prompt = prompt_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let p = profile.style_prompt.trim();
            (!p.is_empty()).then_some(p)
        });
    let endpoint = fal_avatar_model_endpoint(&avatar_model);
    let payload = build_fal_avatar_video_payload_with_prompt(
        &image_url,
        &audio_url,
        &eff_res,
        style_prompt,
    );

    on_progress(&format!("[3/4] Submitting to fal.ai ({eff_res})…"));
    let val = fal_queue_run(api_key, endpoint, &payload, cancel, &mut |p| {
        on_progress(&format!("[3/4] {p}"))
    })?;
    if cancel.load(Ordering::Relaxed) {
        bail!("Avatar generation cancelled");
    }

    let out_url = val["video"]["url"]
        .as_str()
        .or_else(|| val["video_url"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("fal.ai avatar response missing video.url"))?;

    on_progress(&format!("[4/4] Downloading {eff_res} avatar video…"));
    let (dl_st, dl_bytes) =
        http_request_bytes("GET", out_url, &[], None, Duration::from_secs(180))?;
    if !(200..300).contains(&dl_st) || dl_bytes.len() < 1024 {
        bail!("Failed to download generated avatar video (HTTP {dl_st})");
    }

    let video_path = cache_dir.join(format!("{}.mp4", next_unique_id("avatar_cam")));
    fs::write(&video_path, &dl_bytes)?;

    Ok(GeneratedAvatarClipOutcome {
        video_path,
        audio_path: wav_path,
        duration_sec: dur_sec,
        avatar_model,
        resolution: eff_res,
        voice_model: "recording-audio".into(),
        used_cloned_voice: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "openscreen_avatar_test_{tag}_{}_{}",
            std::process::id(),
            now_epoch_sec()
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn make_silent_wav(sec: f64) -> Vec<u8> {
        let sr = 16_000u32;
        let samples = (sec * sr as f64) as usize;
        let data_bytes = (samples * 2) as u32;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&sr.to_le_bytes());
        out.extend_from_slice(&(sr * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        out.resize(44 + data_bytes as usize, 0);
        out
    }

    #[test]
    fn round22_avatar_profile_png_encoder_import_cache_and_clear_roundtrip() {
        let dir = temp_dir("roundtrip");

        // 1. Default profile is quality-first OmniHuman v1.5 @ 1080p, not configured yet
        let init = load_avatar_profile(&dir);
        assert_eq!(init.avatar_model, "omnihuman-v1.5");
        assert_eq!(init.avatar_resolution, "1080p");
        assert!(!init.ready_for_generation());
        assert!(!init.ready_with_cloned_voice());

        // 2. Pure-Rust BGRA -> PNG encoder creates valid PNG magic + chunks
        let bgra = vec![255u8; 4 * 4 * 4];
        let png = encode_bgra_to_png(4, 4, &bgra).unwrap();
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));

        // 3. Import portrait + voice sample -> ready_with_cloned_voice == true
        let src_png = dir.join("user_photo.png");
        fs::write(&src_png, &png).unwrap();
        let after_img = import_avatar_portrait(&dir, &src_png).unwrap();
        assert!(after_img.has_portrait());
        assert!(after_img.ready_for_generation());
        assert!(!after_img.ready_with_cloned_voice());

        let src_wav = dir.join("user_voice.wav");
        fs::write(&src_wav, make_silent_wav(12.0)).unwrap();
        let mut after_voice =
            import_avatar_voice_sample(&dir, &src_wav, Some("Hello OpenScreen")).unwrap();
        assert!(after_voice.ready_with_cloned_voice());
        assert!((after_voice.voice_duration_sec.unwrap() - 12.0).abs() < 0.1);
        assert_eq!(after_voice.voice_transcript, "Hello OpenScreen");

        // 4. Caching a voice clone persists cleanly and invalidates when voice is re-recorded
        after_voice.set_cached_voice_clone("minimax-2.8-hd", "mm_voice_999".into());
        save_avatar_profile(&dir, &after_voice).unwrap();
        let reloaded = load_avatar_profile(&dir);
        assert_eq!(
            reloaded.cached_voice_clone_for("minimax-2.8-hd"),
            Some("mm_voice_999")
        );

        let after_reimport =
            import_avatar_voice_sample(&dir, &src_wav, Some("New sample")).unwrap();
        assert!(
            after_reimport.cached_voice_clone_for("minimax-2.8-hd").is_none(),
            "updating voice sample must invalidate stale cloned voice cache"
        );

        // 5. Clear removes disk artifacts cleanly
        let cleared = clear_avatar_profile(&dir).unwrap();
        assert!(!cleared.has_portrait());
        assert!(!cleared.has_voice_sample());

        let _ = fs::remove_dir_all(&dir);
    }
}
