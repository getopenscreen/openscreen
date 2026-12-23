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
    build_fal_avatar_video_payload_with_prompt, configure_hidden_command,
    extract_exact_audio_slice_wav, fal_avatar_model_endpoint, fal_clone_voice_from_recording,
    fal_normalize_avatar_model, fal_normalize_video_resolution, fal_queue_run, fal_upload_bytes,
    fal_voice_model_uses_cloning, find_ffmpeg_binary, http_request_bytes, measure_wav_duration_sec,
    select_scrub_h264_encoder_args, synthesize_tts_take_with_options, transcode_audio_to_wav_48k,
    DEFAULT_FAL_AVATAR_MODEL_ID, DEFAULT_FAL_AVATAR_RESOLUTION, DEFAULT_FAL_VOICE_MODEL_ID,
};

/// Prompt used once per Avatar profile to generate the reusable silent Idle Loop (`avatar/idle_loop.mp4`).
pub const AVATAR_IDLE_PROMPT: &str = "Subtle natural breathing, occasional gentle eye blinking, relaxed closed mouth, calm neutral listening expression, minimal natural head and posture movement, static camera, no speaking.";

/// Raw duration (seconds) of the silent audio sent once to build the seamless ping-pong Idle Loop.
pub const AVATAR_IDLE_LOOP_RAW_SEC: f64 = 4.0;

/// Safe per-request audio duration ceiling (seconds) per `(avatar_model, resolution)` so long
/// scripts or clip recordings are automatically chunked at natural silence troughs and stitched
/// without silently downgrading the user's chosen resolution.
pub fn avatar_model_max_chunk_sec(model_id: &str, resolution: &str) -> f64 {
    let model = fal_normalize_avatar_model(model_id);
    let res = fal_normalize_video_resolution(resolution);
    match model {
        "kling-avatar-v2-pro" => 270.0,
        "creatify-aurora" => 55.0,
        _ => {
            // OmniHuman v1.5: 30s hard cap at 1080p, 60s at 720p/480p.
            if res == "1080p" {
                26.0
            } else {
                55.0
            }
        }
    }
}

/// One take supplies both the lip-sync video and the voice sample.
pub const AVATAR_CAPTURE_TARGET_SEC: f32 = 10.0;
pub const AVATAR_CAPTURE_SCRIPT_EN: &str =
    "Hello and welcome to OpenScreen. Today I’ll show you how I record my screen and add my voice to a video.";
pub const AVATAR_CAPTURE_SCRIPT_FR: &str =
    "Bonjour et bienvenue dans OpenScreen. Aujourd’hui, je vais vous montrer comment j’enregistre mon écran et comment j’ajoute ma voix à une vidéo.";

/// Spoken words and the separate on-screen instruction. Only the spoken
/// words belong in the voice sample transcript.
pub struct CapturePrompt {
    pub script: &'static str,
    pub instruction: &'static str,
}

pub fn avatar_capture_prompt(locale: &str) -> CapturePrompt {
    let code = locale.trim().replace('_', "-").to_ascii_lowercase();
    let mut tags = code.split('-');
    let language = tags.next().unwrap_or_default();
    let (script, instruction) = match language {
        "ar" => (
            "مرحبًا بكم في أوبن سكرين. سأريكم اليوم كيف أسجّل شاشة الكمبيوتر وأضيف صوتي إلى الفيديو بخطوات بسيطة.",
            "انظر إلى الكاميرا واقرأ النص بصوت عالٍ.",
        ),
        "cs" => (
            "Vítejte v aplikaci OpenScreen. Dnes vám ukážu, jak nahrávám obrazovku a jak k videu přidávám vlastní komentář.",
            "Dívejte se do kamery a přečtěte text nahlas.",
        ),
        "de" => (
            "Hallo und willkommen bei OpenScreen. Heute zeige ich euch, wie ich meinen Bildschirm aufnehme und das Video selbst kommentiere.",
            "Schauen Sie in die Kamera und lesen Sie den Text laut vor.",
        ),
        "es" => (
            "Te doy la bienvenida a OpenScreen. Hoy te voy a mostrar cómo grabo mi pantalla y le pongo voz al vídeo.",
            "Mira a la cámara y lee el texto en voz alta.",
        ),
        "fa" => (
            "سلام، به اوپن اسکرین خوش آمدید. امروز به شما نشان می‌دهم چطور از صفحهٔ نمایش فیلم می‌گیرم و صدای خودم را به ویدیو اضافه می‌کنم.",
            "به دوربین نگاه کنید و متن را با صدای بلند بخوانید.",
        ),
        "fr" => (AVATAR_CAPTURE_SCRIPT_FR, "Regardez la caméra et lisez ce texte à voix haute."),
        "it" => (
            "Ciao e benvenuti in OpenScreen. Oggi vi mostro come registro lo schermo e aggiungo la mia voce al video.",
            "Guarda la videocamera e leggi il testo ad alta voce.",
        ),
        "ja" => (
            "こんにちは。オープンスクリーンへようこそ。今日は画面を録画して、自分の声で動画に解説を加える方法をご紹介します。",
            "カメラを見ながら、声に出して読んでください。",
        ),
        "ko" => (
            "안녕하세요. 오픈스크린에 오신 것을 환영합니다. 오늘은 화면을 녹화하고 영상에 제 목소리로 설명을 넣는 방법을 보여 드릴게요.",
            "카메라를 보면서 소리 내어 읽어 주세요.",
        ),
        "nl" => (
            "Hallo en welkom bij OpenScreen. Vandaag laat ik zien hoe ik mijn scherm opneem en mijn eigen stem aan de video toevoeg.",
            "Kijk in de camera en lees de tekst hardop.",
        ),
        "pl" => (
            "Witam w OpenScreen. Dzisiaj pokażę, jak nagrywam ekran komputera i dodaję do filmu własny komentarz głosowy.",
            "Spójrz w kamerę i przeczytaj tekst na głos.",
        ),
        "pt" => (
            "Olá! Que bom ter você aqui no OpenScreen. Hoje vou mostrar como gravo a tela e coloco minha voz no vídeo.",
            "Olhe para a câmera e leia o texto em voz alta.",
        ),
        "ru" => (
            "Добро пожаловать в OpenScreen. Сегодня я покажу, как записываю видео с экрана и добавляю к нему свой голос.",
            "Смотрите в камеру и прочитайте текст вслух.",
        ),
        "tr" => (
            "Merhaba, OpenScreen’e hoş geldiniz. Bugün size ekranımı nasıl kaydettiğimi ve videoya kendi sesimi nasıl eklediğimi göstereceğim.",
            "Kameraya bakın ve metni yüksek sesle okuyun.",
        ),
        "vi" => (
            "Xin chào, rất vui được gặp bạn tại OpenScreen. Hôm nay tôi sẽ chia sẻ cách quay màn hình và thêm lời bình cho video.",
            "Hãy nhìn vào camera và đọc to đoạn văn này.",
        ),
        "zh" if tags.any(|tag| matches!(tag, "hant" | "tw" | "hk" | "mo")) => (
            "大家好，歡迎使用 OpenScreen。今天我會示範如何錄製螢幕畫面，再用自己的聲音為影片加上旁白。",
            "請看著鏡頭，朗讀這段文字。",
        ),
        "zh" => (
            "大家好，欢迎使用 OpenScreen。今天我来演示如何录制屏幕画面，再用自己的声音给视频加上旁白。",
            "请看着镜头，朗读这段文字。",
        ),
        _ => (AVATAR_CAPTURE_SCRIPT_EN, "Look at the camera and read the text aloud."),
    };
    CapturePrompt { script, instruction }
}

pub fn avatar_capture_script_for_locale(locale: &str) -> &'static str {
    avatar_capture_prompt(locale).script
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
    /// Reusable seamless silent Idle Loop (`config_dir/avatar/idle_loop.mp4`) generated once on
    /// demand on the first script/clip-audio avatar render and reused across all projects ($0).
    #[serde(default)]
    pub idle_loop_path: Option<String>,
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
            idle_loop_path: None,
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

    pub fn has_idle_loop(&self) -> bool {
        self.idle_loop_path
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
    if prof
        .idle_loop_path
        .as_deref()
        .is_some_and(|p| !Path::new(p).is_file())
    {
        prof.idle_loop_path = None;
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
    // Changing portrait invalidates any previously generated idle loop so the next render refreshes it.
    if let Some(old_idle) = profile.idle_loop_path.take() {
        let _ = fs::remove_file(old_idle);
    }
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

/// Save a guided capture bundle (`portrait.png` + `voice_sample.wav` + transcript +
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
        if let Some(old_idle) = profile.idle_loop_path.take() {
            let _ = fs::remove_file(old_idle);
        }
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
    /// Optional target clip duration (seconds). When greater than the synthesized speech length,
    /// the generated avatar is seamlessly padded with the profile's reusable Idle Loop + silence.
    #[serde(default)]
    pub target_duration_sec: Option<f64>,
}

/// Parse an uncompressed 16-bit PCM RIFF WAVE buffer into `(sample_rate, channels, pcm_data)`.
fn parse_pcm16_wav(bytes: &[u8]) -> Option<(u32, u16, &[u8])> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12usize;
    let mut fmt_tag = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let tag = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
        pos += 8;
        let end = pos.saturating_add(size).min(bytes.len());
        if tag == b"fmt " && end - pos >= 16 {
            let raw_fmt = u16::from_le_bytes(bytes[pos..pos + 2].try_into().ok()?);
            fmt_tag = if raw_fmt == 0xFFFE && end - pos >= 26 {
                u16::from_le_bytes(bytes[pos + 24..pos + 26].try_into().ok()?)
            } else {
                raw_fmt
            };
            channels = u16::from_le_bytes(bytes[pos + 2..pos + 4].try_into().ok()?);
            sample_rate = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?);
            bits_per_sample = u16::from_le_bytes(bytes[pos + 14..pos + 16].try_into().ok()?);
        } else if tag == b"data" {
            data = Some(&bytes[pos..end]);
        }
        pos = end + (size & 1);
    }
    if fmt_tag == 1 && bits_per_sample == 16 && channels >= 1 && sample_rate >= 8_000 {
        data.map(|d| (sample_rate, channels, d))
    } else {
        None
    }
}

/// Write a standard PCM16 RIFF WAVE file.
pub(crate) fn write_pcm16_wav(path: &Path, sample_rate: u32, channels: u16, pcm_bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let ch = channels.max(1);
    let sr = sample_rate.max(8_000);
    let block_align = ch * 2;
    let aligned_len = (pcm_bytes.len() / block_align as usize) * block_align as usize;
    let data_bytes = aligned_len as u32;
    let byte_rate = sr * u32::from(block_align);
    let mut out = Vec::with_capacity(44 + aligned_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32.saturating_add(data_bytes)).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&ch.to_le_bytes());
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    out.extend_from_slice(&pcm_bytes[..aligned_len]);
    fs::write(path, &out)?;
    Ok(())
}

/// Pure-Rust generator for a clean silent PCM16 WAV (used for the one-time Idle Loop render).
pub fn write_silent_pcm16_wav(path: &Path, duration_sec: f64, sample_rate: u32) -> Result<()> {
    let sr = sample_rate.max(16_000);
    let frames = ((duration_sec.max(0.5)) * f64::from(sr)).round() as usize;
    let pcm = vec![0u8; frames * 2];
    write_pcm16_wav(path, sr, 1, &pcm)
}

/// Plan silence-aware `(start_sec, end_sec)` chunk ranges so every chunk respects `max_chunk_sec`
/// while splitting at the quietest 50 ms RMS trough in `[62%..100%]` of `max_chunk_sec` instead of
/// mid-word.
pub fn plan_silence_aware_chunks(wav_bytes: &[u8], max_chunk_sec: f64) -> Vec<(f64, f64)> {
    let max_c = max_chunk_sec.max(4.0);
    let total_dur = measure_wav_duration_sec(wav_bytes).unwrap_or(0.0);
    if total_dur <= 0.05 {
        return Vec::new();
    }
    if total_dur <= max_c {
        return vec![(0.0, total_dur)];
    }

    // Build 50 ms RMS energy envelope when PCM16 is parseable; otherwise fall back to clean uniform splits.
    let win_sec = 0.05_f64;
    let rms_env: Vec<f32> = if let Some((sr, ch, data)) = parse_pcm16_wav(wav_bytes) {
        let ch_n = usize::from(ch.max(1));
        let frame_bytes = ch_n * 2;
        let total_frames = data.len() / frame_bytes;
        let win_frames = ((f64::from(sr) * win_sec).round() as usize).max(1);
        let n_bins = total_frames.div_ceil(win_frames);
        let mut env = Vec::with_capacity(n_bins);
        for b in 0..n_bins {
            let f0 = b * win_frames;
            let f1 = ((b + 1) * win_frames).min(total_frames);
            let mut sum_sq = 0.0_f64;
            let mut cnt = 0usize;
            for f in f0..f1 {
                let off = f * frame_bytes;
                let s = i16::from_le_bytes([data[off], data[off + 1]]) as f64 / 32768.0;
                sum_sq += s * s;
                cnt += 1;
            }
            env.push(if cnt > 0 {
                (sum_sq / cnt as f64).sqrt() as f32
            } else {
                0.0
            });
        }
        env
    } else {
        Vec::new()
    };

    let mut chunks = Vec::new();
    let mut cur = 0.0_f64;
    while total_dur - cur > max_c + 0.05 {
        let lo = cur + max_c * 0.62;
        let hi = (cur + max_c).min(total_dur - 1.0);
        let split_t = if !rms_env.is_empty() && hi > lo {
            let b0 = (lo / win_sec).floor() as usize;
            let b1 = ((hi / win_sec).ceil() as usize).min(rms_env.len().saturating_sub(1));
            let mut best_b = b1;
            let mut best_rms = f32::MAX;
            for (idx, &val) in rms_env.iter().enumerate().take(b1 + 1).skip(b0) {
                if val < best_rms {
                    best_rms = val;
                    best_b = idx;
                }
            }
            ((best_b as f64 + 0.5) * win_sec).clamp(lo, hi)
        } else {
            hi
        };
        chunks.push((cur, split_t));
        cur = split_t;
    }
    if total_dur - cur > 0.05 {
        chunks.push((cur, total_dur));
    }
    chunks
}

/// Slice `[start_sec..end_sec]` from a WAV file into `dst_wav` (pure-Rust fast path for PCM16 WAV,
/// FFmpeg fallback otherwise).
fn slice_wav_range_sec(src_wav: &Path, start_sec: f64, end_sec: f64, dst_wav: &Path) -> Result<f64> {
    let dur = (end_sec - start_sec).max(0.2);
    if let Ok(bytes) = fs::read(src_wav) {
        if let Some((sr, ch, data)) = parse_pcm16_wav(&bytes) {
            let frame_bytes = usize::from(ch.max(1)) * 2;
            let total_frames = data.len() / frame_bytes;
            let f0 = ((start_sec.max(0.0) * f64::from(sr)).round() as usize).min(total_frames);
            let f1 = ((end_sec.max(start_sec + 0.2) * f64::from(sr)).round() as usize).min(total_frames);
            if f1 > f0 {
                write_pcm16_wav(dst_wav, sr, ch, &data[f0 * frame_bytes..f1 * frame_bytes])?;
                return Ok((f1 - f0) as f64 / f64::from(sr));
            }
        }
    }
    extract_exact_audio_slice_wav(src_wav, dst_wav, start_sec, dur)
}

/// Pad a PCM16 WAV with `lead_sec` leading silence and trailing silence up to `total_dur_sec`.
pub fn pad_wav_with_silence(
    src_wav: &Path,
    lead_sec: f64,
    total_dur_sec: f64,
    dst_wav: &Path,
) -> Result<f64> {
    let bytes = fs::read(src_wav)?;
    let (sr, ch, data) = parse_pcm16_wav(&bytes).ok_or_else(|| {
        anyhow::anyhow!("Cannot pad non-PCM16 WAV: {}", src_wav.display())
    })?;
    let frame_bytes = usize::from(ch.max(1)) * 2;
    let lead_frames = (lead_sec.max(0.0) * f64::from(sr)).round() as usize;
    let src_frames = data.len() / frame_bytes;
    let target_frames = ((total_dur_sec.max(0.5) * f64::from(sr)).round() as usize)
        .max(lead_frames + src_frames);
    let mut pcm = vec![0u8; target_frames * frame_bytes];
    let dst_off = lead_frames * frame_bytes;
    let copy_len = (src_frames * frame_bytes).min(pcm.len().saturating_sub(dst_off));
    pcm[dst_off..dst_off + copy_len].copy_from_slice(&data[..copy_len]);
    write_pcm16_wav(dst_wav, sr, ch, &pcm)?;
    Ok(target_frames as f64 / f64::from(sr))
}

/// Re-encode a downloaded cloud MP4 with dense keyframes (`-g 12`, zero B-frames where supported,
/// `yuv420p`, `+faststart`) so timeline scrubbing is silky smooth at 60 fps instead of snapping to
/// keyframe `0.0s`. Falls back to copying the raw MP4 if FFmpeg is unavailable.
pub fn normalize_video_for_scrubbing(src_mp4: &Path, dst_mp4: &Path) -> Result<()> {
    let Some(ffmpeg) = find_ffmpeg_binary() else {
        if src_mp4 != dst_mp4 {
            fs::copy(src_mp4, dst_mp4)?;
        }
        return Ok(());
    };
    if let Some(parent) = dst_mp4.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_out = dst_mp4.with_extension("scrub_tmp.mp4");
    let enc_args = select_scrub_h264_encoder_args(&ffmpeg);
    let mut cmd = std::process::Command::new(&ffmpeg);
    configure_hidden_command(&mut cmd);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(src_mp4)
        .args(["-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2,format=yuv420p"])
        .args(&enc_args)
        .args(["-pix_fmt", "yuv420p", "-c:a", "copy", "-movflags", "+faststart"])
        .arg(&tmp_out);
    let ok = cmd.output().is_ok_and(|o| o.status.success() && tmp_out.is_file());
    if !ok {
        // Retry without audio stream (e.g. video-only clips).
        let _ = fs::remove_file(&tmp_out);
        let mut cmd2 = std::process::Command::new(&ffmpeg);
        configure_hidden_command(&mut cmd2);
        cmd2.args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
            .arg(src_mp4)
            .args(["-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2,format=yuv420p"])
            .args(&enc_args)
            .args(["-pix_fmt", "yuv420p", "-an", "-movflags", "+faststart"])
            .arg(&tmp_out);
        let out2 = cmd2.output()?;
        if !out2.status.success() || !tmp_out.is_file() {
            let _ = fs::remove_file(&tmp_out);
            bail!(
                "FFmpeg scrub normalization failed: {}",
                String::from_utf8_lossy(&out2.stderr).trim()
            );
        }
    }
    if dst_mp4.exists() {
        let _ = fs::remove_file(dst_mp4);
    }
    fs::rename(&tmp_out, dst_mp4)?;
    Ok(())
}

/// Extract the final decoded frame of a chunk MP4 as PNG for seamless last-frame chaining.
fn extract_last_frame_png(ffmpeg: &Path, video_mp4: &Path, out_png: &Path) -> Result<()> {
    let mut cmd = std::process::Command::new(ffmpeg);
    configure_hidden_command(&mut cmd);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-sseof", "-0.12", "-i"])
        .arg(video_mp4)
        .args(["-update", "1", "-frames:v", "1"])
        .arg(out_png);
    let ok = cmd
        .output()
        .is_ok_and(|o| o.status.success() && out_png.is_file() && fs::metadata(out_png).is_ok_and(|m| m.len() > 256));
    if ok {
        return Ok(());
    }
    // Fallback for ultra-short clips where `-sseof -0.12` predates stream start.
    let mut cmd2 = std::process::Command::new(ffmpeg);
    configure_hidden_command(&mut cmd2);
    cmd2.args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(video_mp4)
        .args(["-vf", "select='eq(n,0)'", "-frames:v", "1"])
        .arg(out_png);
    let out2 = cmd2.output()?;
    if !out2.status.success() || !out_png.is_file() {
        bail!(
            "FFmpeg failed to extract last frame: {}",
            String::from_utf8_lossy(&out2.stderr).trim()
        );
    }
    Ok(())
}

/// Concatenate multiple ordered chunk MP4s with uniform frame format, mux the continuous master
/// WAV audio, and output a scrub-normalized H.264 MP4 (`-g 12 -bf 0 +faststart`).
pub fn stitch_video_chunks_with_audio(
    chunk_mp4s: &[PathBuf],
    master_wav: &Path,
    out_mp4: &Path,
) -> Result<()> {
    if chunk_mp4s.is_empty() {
        bail!("No avatar chunks to stitch");
    }
    if chunk_mp4s.len() == 1 {
        return normalize_video_for_scrubbing(&chunk_mp4s[0], out_mp4);
    }
    let ffmpeg = find_ffmpeg_binary()
        .ok_or_else(|| anyhow::anyhow!("FFmpeg is required to stitch multi-chunk avatar videos"))?;
    if let Some(parent) = out_mp4.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut cmd = std::process::Command::new(&ffmpeg);
    configure_hidden_command(&mut cmd);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error"]);
    for c in chunk_mp4s {
        cmd.arg("-i").arg(c);
    }
    let audio_idx = chunk_mp4s.len();
    cmd.arg("-i").arg(master_wav);

    let mut filter = String::new();
    // Normalize input 0 first, then chain `scale2ref` pass-through `[r0]..[r{n-1}]` so every pad
    // has a single consumer (required by FFmpeg <= 6.x as well as FFmpeg 7/8).
    filter.push_str(
        "[0:v]fps=25,scale=trunc(iw/2)*2:trunc(ih/2)*2,setsar=1,setpts=PTS-STARTPTS,format=yuv420p[r0];",
    );
    for i in 1..chunk_mp4s.len() {
        let prev = i - 1;
        filter.push_str(&format!(
            "[{i}:v][r{prev}]scale2ref=flags=bicubic[vs{i}][r{i}];[vs{i}]fps=25,setsar=1,setpts=PTS-STARTPTS,format=yuv420p[v{i}];"
        ));
    }
    filter.push_str(&format!("[r{}]", chunk_mp4s.len() - 1));
    for i in 1..chunk_mp4s.len() {
        filter.push_str(&format!("[v{i}]"));
    }
    filter.push_str(&format!("concat=n={}:v=1:a=0[vout]", chunk_mp4s.len()));

    let enc_args = select_scrub_h264_encoder_args(&ffmpeg);
    cmd.args(["-filter_complex", &filter, "-map", "[vout]", "-map"])
        .arg(format!("{audio_idx}:a:0"))
        .args(&enc_args)
        .args([
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-shortest",
            "-movflags",
            "+faststart",
        ])
        .arg(out_mp4);

    let out = cmd.output()?;
    if !out.status.success() || !out_mp4.is_file() {
        bail!(
            "FFmpeg multi-chunk avatar stitch failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Convert a raw silent avatar video (`~4s`) into a seamless ping-pong looping MP4 (`~8s`,
/// forward + reversed, video-only, scrub-normalized `-g 12 -bf 0`) stored in `avatar/idle_loop.mp4`.
pub fn make_ping_pong_idle_loop(raw_idle_mp4: &Path, out_loop_mp4: &Path) -> Result<()> {
    let ffmpeg = find_ffmpeg_binary()
        .ok_or_else(|| anyhow::anyhow!("FFmpeg is required to build the avatar Idle Loop"))?;
    if let Some(parent) = out_loop_mp4.parent() {
        fs::create_dir_all(parent)?;
    }
    let enc_args = select_scrub_h264_encoder_args(&ffmpeg);
    let vf = "[0:v]fps=25,scale=trunc(iw/2)*2:trunc(ih/2)*2,setsar=1,format=yuv420p,split=2[f][r0];[r0]reverse[r];[f][r]concat=n=2:v=1:a=0,setpts=PTS-STARTPTS,format=yuv420p[vout]";
    let mut cmd = std::process::Command::new(&ffmpeg);
    configure_hidden_command(&mut cmd);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(raw_idle_mp4)
        .args(["-filter_complex", vf, "-map", "[vout]"])
        .args(&enc_args)
        .args(["-pix_fmt", "yuv420p", "-an", "-movflags", "+faststart"])
        .arg(out_loop_mp4);
    let out = cmd.output()?;
    if !out.status.success() || !out_loop_mp4.is_file() {
        bail!(
            "FFmpeg ping-pong idle loop failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Pad a talking avatar with the same transitions used by the script timeline.
pub fn pad_avatar_video_with_idle_loop(
    speech_mp4: &Path,
    idle_loop_mp4: &Path,
    speech_dur_sec: f64,
    lead_sec: f64,
    total_dur_sec: f64,
    out_mp4: &Path,
) -> Result<()> {
    compose_multi_cue_avatar_video(
        &[(lead_sec, speech_dur_sec, speech_mp4.to_owned())],
        Some(idle_loop_mp4),
        total_dur_sec,
        out_mp4,
    )
}

/// Submit one single `(image, wav)` pair to fal.ai and download the raw rendered MP4.
#[allow(clippy::too_many_arguments)]
fn render_single_fal_avatar_chunk(
    api_key: &str,
    avatar_model: &str,
    resolution: &str,
    image_path: &Path,
    wav_path: &Path,
    style_prompt: Option<&str>,
    raw_out_mp4: &Path,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&str),
) -> Result<()> {
    let img_bytes = fs::read(image_path)?;
    let (p_ext, p_mime) = detect_image_ext_and_mime(image_path, &img_bytes)?;
    let image_url = fal_upload_bytes(api_key, &format!("portrait.{p_ext}"), p_mime, &img_bytes)?;
    let audio_bytes = fs::read(wav_path)?;
    let audio_url = fal_upload_bytes(api_key, "avatar_audio.wav", "audio/wav", &audio_bytes)?;

    let endpoint = fal_avatar_model_endpoint(avatar_model);
    let payload =
        build_fal_avatar_video_payload_with_prompt(&image_url, &audio_url, resolution, style_prompt);
    let val = fal_queue_run(api_key, endpoint, &payload, cancel, on_progress)?;
    if cancel.load(Ordering::Relaxed) {
        bail!("Avatar generation cancelled");
    }

    let out_url = val["video"]["url"]
        .as_str()
        .or_else(|| val["video_url"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("fal.ai avatar response missing video.url"))?;

    let (dl_st, dl_bytes) =
        http_request_bytes("GET", out_url, &[], None, Duration::from_secs(180))?;
    if !(200..300).contains(&dl_st) || dl_bytes.len() < 1024 {
        bail!("Failed to download generated avatar video (HTTP {dl_st})");
    }
    fs::write(raw_out_mp4, &dl_bytes)?;
    Ok(())
}

/// Render a speech WAV of arbitrary duration through the chosen avatar model:
/// - Automatically splits long audio at natural silence troughs whenever `dur > max_chunk_sec`,
/// - Chains the last decoded frame of chunk `N` into chunk `N+1` for seamless pose continuity
///   (resetting to clean `portrait_path` every 3 chained chunks to prevent identity drift),
/// - Stitches all chunks with the continuous master WAV and scrub-normalizes (`-g 12 -bf 0`).
#[allow(clippy::too_many_arguments)]
fn render_stitched_avatar_video(
    cache_dir: &Path,
    api_key: &str,
    avatar_model: &str,
    resolution: &str,
    portrait_path: &Path,
    master_wav: &Path,
    style_prompt: Option<&str>,
    upload_step_tag: &str,
    render_step_tag: &str,
    download_step_tag: &str,
    final_mp4: &Path,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&str),
) -> Result<()> {
    let wav_bytes = fs::read(master_wav)?;
    let max_chunk = avatar_model_max_chunk_sec(avatar_model, resolution);
    let ranges = plan_silence_aware_chunks(&wav_bytes, max_chunk);
    if ranges.is_empty() {
        bail!("Avatar audio track is empty");
    }

    if ranges.len() == 1 {
        let raw_mp4 = cache_dir.join(format!("{}_raw.mp4", next_unique_id("avatar_chunk")));
        let dur_s = ranges[0].1 - ranges[0].0;
        on_progress(&format!(
            "{upload_step_tag} Uploading portrait & audio ({dur_s:.1}s)…"
        ));
        let res = render_single_fal_avatar_chunk(
            api_key,
            avatar_model,
            resolution,
            portrait_path,
            master_wav,
            style_prompt,
            &raw_mp4,
            cancel,
            &mut |p| on_progress(&format!("{render_step_tag} {p}")),
        );
        if let Err(err) = res {
            let _ = fs::remove_file(&raw_mp4);
            return Err(err);
        }
        on_progress(&format!(
            "{download_step_tag} Optimizing {resolution} video for scrubbing…"
        ));
        let norm_res = normalize_video_for_scrubbing(&raw_mp4, final_mp4);
        let _ = fs::remove_file(&raw_mp4);
        return norm_res;
    }

    // Multi-chunk path with silence-aware boundaries & last-frame continuity chaining.
    let ffmpeg = find_ffmpeg_binary().ok_or_else(|| {
        anyhow::anyhow!(
            "Audio exceeds single-pass limit ({max_chunk:.0}s) and FFmpeg is required for multi-chunk stitching"
        )
    })?;
    let total_chunks = ranges.len();
    let mut chunk_mp4s: Vec<PathBuf> = Vec::with_capacity(total_chunks);
    let mut temp_files: Vec<PathBuf> = Vec::new();
    let mut current_img: PathBuf = portrait_path.to_path_buf();

    for (idx, &(t0, t1)) in ranges.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            for f in &temp_files {
                let _ = fs::remove_file(f);
            }
            bail!("Avatar generation cancelled");
        }
        let n = idx + 1;
        let seg_wav = cache_dir.join(format!("{}_c{n}.wav", next_unique_id("avatar_seg")));
        slice_wav_range_sec(master_wav, t0, t1, &seg_wav)?;
        temp_files.push(seg_wav.clone());

        let seg_mp4 = cache_dir.join(format!("{}_c{n}.mp4", next_unique_id("avatar_seg")));
        temp_files.push(seg_mp4.clone());

        on_progress(&format!(
            "{upload_step_tag} Chunk {n}/{total_chunks} ({:.1}s) · Uploading…",
            t1 - t0
        ));
        if let Err(err) = render_single_fal_avatar_chunk(
            api_key,
            avatar_model,
            resolution,
            &current_img,
            &seg_wav,
            style_prompt,
            &seg_mp4,
            cancel,
            &mut |p| on_progress(&format!("{render_step_tag} Chunk {n}/{total_chunks} · {p}")),
        ) {
            for f in &temp_files {
                let _ = fs::remove_file(f);
            }
            return Err(err);
        }
        chunk_mp4s.push(seg_mp4.clone());

        // Chain last frame into the next chunk for seamless pose continuity (resetting to clean
        // portrait every 3 chained chunks to prevent identity/texture drift).
        if n < total_chunks {
            if n.is_multiple_of(3) {
                current_img = portrait_path.to_path_buf();
            } else {
                let last_png =
                    cache_dir.join(format!("{}_c{n}_last.png", next_unique_id("avatar_seg")));
                if extract_last_frame_png(&ffmpeg, &seg_mp4, &last_png).is_ok() {
                    temp_files.push(last_png.clone());
                    current_img = last_png;
                } else {
                    current_img = portrait_path.to_path_buf();
                }
            }
        }
    }

    on_progress(&format!(
        "{download_step_tag} Stitching {total_chunks} chunks & optimizing for scrubbing…"
    ));
    let stitch_res = stitch_video_chunks_with_audio(&chunk_mp4s, master_wav, final_mp4);
    for f in &temp_files {
        let _ = fs::remove_file(f);
    }
    stitch_res
}

/// Ensure the profile's reusable silent Idle Loop (`config_dir/avatar/idle_loop.mp4`) exists.
/// - If already present on disk, returns immediately (`0 ms`, `$0`).
/// - Otherwise generates a 4 s silent loop ONCE via fal.ai, builds a seamless ping-pong MP4
///   (`-g 12 -bf 0`), and caches `idle_loop_path` in `profile.json` for every future project!
pub fn ensure_avatar_idle_loop(
    config_dir: &Path,
    api_key: &str,
    avatar_model_override: Option<&str>,
    resolution_override: Option<&str>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&str),
) -> Result<PathBuf> {
    let mut profile = load_avatar_profile(config_dir);
    if let Some(existing) = profile
        .idle_loop_path
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return Ok(existing);
    }
    let portrait_path = profile
        .portrait_path
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "My Avatar has no portrait photo yet — open AI Settings -> Voice & Lip-Sync first"
            )
        })?;
    if api_key.trim().is_empty() {
        bail!("Missing fal.ai API key — add your key in AI Settings -> Voice & Lip-Sync");
    }

    let avatar_model = fal_normalize_avatar_model(
        avatar_model_override.unwrap_or(&profile.avatar_model),
    )
    .to_owned();
    let resolution = fal_normalize_video_resolution(
        resolution_override.unwrap_or(&profile.avatar_resolution),
    )
    .to_owned();

    let dir = avatar_dir(config_dir);
    fs::create_dir_all(&dir)?;
    let silent_wav = dir.join(format!("{}.wav", next_unique_id("idle_silence")));
    let raw_mp4 = dir.join(format!("{}.mp4", next_unique_id("idle_raw")));
    let final_loop = dir.join("idle_loop.mp4");

    write_silent_pcm16_wav(&silent_wav, AVATAR_IDLE_LOOP_RAW_SEC, 48_000)?;
    let res = render_single_fal_avatar_chunk(
        api_key,
        &avatar_model,
        &resolution,
        &portrait_path,
        &silent_wav,
        Some(AVATAR_IDLE_PROMPT),
        &raw_mp4,
        cancel,
        on_progress,
    );
    let _ = fs::remove_file(&silent_wav);
    if let Err(err) = res {
        let _ = fs::remove_file(&raw_mp4);
        return Err(err);
    }

    let build_res = if find_ffmpeg_binary().is_some() {
        make_ping_pong_idle_loop(&raw_mp4, &final_loop)
    } else {
        fs::copy(&raw_mp4, &final_loop).map(|_| ()).map_err(Into::into)
    };
    let _ = fs::remove_file(&raw_mp4);
    build_res?;

    profile.idle_loop_path = Some(final_loop.to_string_lossy().into_owned());
    save_avatar_profile(config_dir, &profile)?;
    Ok(final_loop)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedAvatarClipOutcome {
    pub video_path: PathBuf,
    pub audio_path: PathBuf,
    pub duration_sec: f64,
    /// Duration of the actual spoken dialogue (before any trailing Idle Loop padding) so
    /// transcript words and captions align tightly to speech rather than trailing silence.
    #[serde(default)]
    pub speech_duration_sec: f64,
    pub avatar_model: String,
    pub resolution: String,
    pub voice_model: String,
    pub used_cloned_voice: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AvatarTimelineCueInput {
    pub start_sec: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AvatarTimelineCueResolved {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateAvatarTimelineRequest {
    pub target_duration_sec: f64,
    pub segments: Vec<AvatarTimelineCueInput>,
    pub voice_model: Option<String>,
    pub avatar_model: Option<String>,
    pub resolution: Option<String>,
    pub prompt: Option<String>,
    pub language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedAvatarTimelineOutcome {
    pub video_path: PathBuf,
    pub audio_path: PathBuf,
    pub duration_sec: f64,
    pub cues: Vec<AvatarTimelineCueResolved>,
    pub avatar_model: String,
    pub resolution: String,
    pub voice_model: String,
    pub used_cloned_voice: bool,
    pub idle_loop_path: Option<PathBuf>,
}

/// Estimate spoken TTS duration (seconds) from written script text so timeline speech pills in
/// the Avatar Script Studio resize dynamically as the user types (~150 wpm + punctuation pauses).
pub fn estimate_speech_duration_sec(text: &str) -> f64 {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 1.2;
    }
    let words = trimmed.split_whitespace().count();
    let base = (words as f64) / 2.55;
    let commas = trimmed.matches([',', ';', ':']).count() as f64 * 0.16;
    let sentences = trimmed.matches(['.', '!', '?']).count() as f64 * 0.28;
    let breaks = trimmed.matches('\n').count() as f64 * 0.35;
    (base + commas + sentences + breaks + 0.35).clamp(1.0, 300.0)
}

/// Sample-accurate pure-Rust PCM16 mixer placing multiple timed speech WAVs onto a single
/// continuous 48 kHz mono WAV track of exact length `total_dur_sec` (silent outside speech cues).
pub fn compose_multi_cue_avatar_audio_wav(
    cues: &[(f64, PathBuf)],
    total_dur_sec: f64,
    out_wav: &Path,
) -> Result<f64> {
    let out_sr: u32 = 48_000;
    let mut required_dur = total_dur_sec.max(0.5);
    let mut decoded: Vec<(f64, u32, Vec<f32>)> = Vec::with_capacity(cues.len());
    for (start_sec, wav_path) in cues {
        let bytes = fs::read(wav_path)
            .with_context(|| format!("failed to read cue WAV {}", wav_path.display()))?;
        let (sr, ch, data) = parse_pcm16_wav(&bytes).ok_or_else(|| {
            anyhow::anyhow!("cue audio is not uncompressed PCM16 WAV: {}", wav_path.display())
        })?;
        let ch_n = usize::from(ch.max(1));
        let frame_bytes = ch_n * 2;
        let frames = data.len() / frame_bytes;
        let mut mono = Vec::with_capacity(frames);
        for f in 0..frames {
            let mut acc = 0.0_f32;
            for c in 0..ch_n {
                let off = f * frame_bytes + c * 2;
                acc += f32::from(i16::from_le_bytes([data[off], data[off + 1]])) / 32768.0;
            }
            mono.push(acc / ch_n as f32);
        }
        let cue_dur = frames as f64 / f64::from(sr);
        required_dur = required_dur.max(start_sec.max(0.0) + cue_dur);
        decoded.push((start_sec.max(0.0), sr, mono));
    }

    let out_frames = (required_dur * f64::from(out_sr)).ceil() as usize;
    let mut mix = vec![0.0_f32; out_frames];
    for (start_sec, src_sr, mono) in decoded {
        if mono.is_empty() {
            continue;
        }
        let start_idx = (start_sec * f64::from(out_sr)).round() as usize;
        let ratio = f64::from(src_sr) / f64::from(out_sr);
        let dst_len = ((mono.len() as f64) / ratio).round() as usize;
        for i in 0..dst_len {
            let dst_i = start_idx + i;
            if dst_i >= mix.len() {
                break;
            }
            let src_pos = i as f64 * ratio;
            let idx0 = (src_pos.floor() as usize).min(mono.len() - 1);
            let idx1 = (idx0 + 1).min(mono.len() - 1);
            let frac = (src_pos - idx0 as f64) as f32;
            let s = mono[idx0] + (mono[idx1] - mono[idx0]) * frac;
            mix[dst_i] = (mix[dst_i] + s).clamp(-1.0, 1.0);
        }
    }

    let mut pcm_bytes = Vec::with_capacity(mix.len() * 2);
    for s in mix {
        let q = (s * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
        pcm_bytes.extend_from_slice(&q.to_le_bytes());
    }
    write_pcm16_wav(out_wav, out_sr, 1, &pcm_bytes)?;
    Ok(out_frames as f64 / f64::from(out_sr))
}

// Compare small grayscale frames locally. A failed probe must never prevent an
// otherwise playable video from rendering. A regular idle loop is about 8 s.
const THUMB_BYTES: usize = 48 * 28;

fn avatar_thumbnails(ffmpeg: &Path, path: &Path, start: f64, count: usize) -> Vec<u8> {
    let mut cmd = std::process::Command::new(ffmpeg);
    configure_hidden_command(&mut cmd);
    let result = cmd
        .args(["-nostdin", "-v", "error", "-ss"])
        .arg(format!("{start:.3}"))
        .arg("-i")
        .arg(path)
        .args(["-an", "-vf", "fps=25,scale=48:28,format=gray", "-frames:v"])
        .arg(count.to_string())
        .args(["-f", "rawvideo", "-"])
        .output();
    match result {
        Ok(out) if out.status.success() => out.stdout,
        _ => Vec::new(),
    }
}

fn best_idle_phase(idle: &[u8], targets: &[(usize, Vec<u8>)]) -> usize {
    let frames = idle.len() / THUMB_BYTES;
    if frames < 2 || targets.is_empty() {
        return 0;
    }
    (0..frames)
        .min_by_key(|phase| {
            let mut error = 0_u64;
            for (offset, target) in targets {
                let i = (phase + offset) % frames * THUMB_BYTES;
                for (a, b) in idle[i..i + THUMB_BYTES].iter().zip(target) {
                    error += u64::from(a.abs_diff(*b));
                }
            }
            error
        })
        .unwrap_or(0)
}

/// Compose an arbitrary list of sorted, non-overlapping timed speech clips `(start_sec, dur_sec, mp4)`
/// with automatic looping `idle_loop_mp4` segments before, between, and after speech cues, joined
/// via smooth crossfades into one H.264 MP4, rounded to the closest 25 fps frame.
pub fn compose_multi_cue_avatar_video(
    cues: &[(f64, f64, PathBuf)],
    idle_loop_mp4: Option<&Path>,
    total_dur_sec: f64,
    out_mp4: &Path,
) -> Result<()> {
    if cues.is_empty() {
        bail!("No speech cues provided to compose avatar timeline");
    }
    // Quantize absolute cue positions once. Rounding each duration or subtracting a
    // dissolve from the assembled length makes the lips drift against the master WAV.
    const FPS: u64 = 25;
    let frame = |sec: f64| (sec * FPS as f64).round() as u64;
    let seconds = |n: u64| n as f64 / FPS as f64;
    struct Span<'a> {
        path: &'a Path,
        idle: bool,
        start: u64,
        end: u64,
    }

    let idle = idle_loop_mp4.filter(|p| p.is_file());
    let mut spans = Vec::new();
    let mut cursor = 0;
    for (start, dur, path) in cues {
        let start = start.max(0.0);
        let end = frame(start + dur);
        let start = frame(start).max(cursor);
        if end <= start {
            continue;
        }
        // The studio inserts a 150 ms minimum pause. A glimpse of a different
        // idle pose there would create two jumps instead of a single transition.
        if let Some(path) = idle.filter(|_| start - cursor >= 6) {
            spans.push(Span {
                path,
                idle: true,
                start: cursor,
                end: start,
            });
        }
        spans.push(Span {
            path,
            idle: false,
            start,
            end,
        });
        cursor = end;
    }
    if spans.is_empty() {
        bail!("Avatar timeline contains no visible speech frames");
    }
    let total = frame(total_dur_sec).max(cursor);
    if let Some(path) = idle.filter(|_| total - cursor >= 6) {
        spans.push(Span {
            path,
            idle: true,
            start: cursor,
            end: total,
        });
    }

    let ffmpeg = find_ffmpeg_binary().ok_or_else(|| {
        anyhow::anyhow!("FFmpeg is required to compose multi-cue avatar timeline")
    })?;
    if let Some(parent) = out_mp4.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut cmd = std::process::Command::new(&ffmpeg);
    configure_hidden_command(&mut cmd);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error"]);
    for span in &spans {
        if span.idle {
            cmd.args(["-stream_loop", "-1"]);
        }
        cmd.arg("-i").arg(span.path);
    }

    // Give each join a window on the master clock. Allow more time to settle
    // into the idle pose, but keep speech-to-speech blends short to avoid a
    // double mouth. A missing idle source holds the last pose through long gaps.
    let mut windows = Vec::new();
    for pair in spans.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let gap = b.start - a.end;
        let center = b.start - gap.min(5) / 2;
        // Odd windows avoid a 50/50 double exposure of two different head
        // positions. Bias the extra frame toward idle to keep lips readable.
        let (before, after) = match (a.idle, b.idle) {
            (true, _) => (3, 2),
            (_, true) => (2, 3),
            _ => (2, 1),
        };
        let left = before.min((a.end - a.start) / 2);
        let right = after.min((b.end - b.start) / 2);
        windows.push((center - left, center + right));
    }

    // Sample one cycle, bounding memory for imported videos of unknown length.
    // If the probe hits its limit we don't know the period, so skip matching.
    let idle_frames = spans
        .iter()
        .find(|s| s.idle)
        .map(|s| avatar_thumbnails(&ffmpeg, s.path, 0.0, 301))
        .filter(|data| data.len() < 301 * THUMB_BYTES)
        .unwrap_or_default();

    // Build the reference chain first so every scale2ref pad has exactly one
    // consumer (FFmpeg 6 through 8). Avoid rounding the face through repeated
    // YUV420 conversions at each successive join.
    let mut filter = String::from("[0:v]scale=trunc(iw/2)*2:trunc(ih/2)*2[r0];");
    for i in 1..spans.len() {
        let prev = i - 1;
        filter.push_str(&format!(
            "[{i}:v][r{prev}]scale2ref=flags=bicubic[vs{i}][r{i}];"
        ));
    }
    for (i, span) in spans.iter().enumerate() {
        let input = if i == 0 {
            format!("r{}", spans.len() - 1)
        } else {
            format!("vs{i}")
        };
        let from = if i == 0 { 0 } else { windows[i - 1].0 };
        let until = windows.get(i).map_or(total, |w| w.1);
        let len = until - from;
        // Pick a single loop phase fitting both adjacent poses. Never move a
        // speaking frame or change playback speed to improve a match.
        let mut phase = 0;
        if span.idle && !idle_frames.is_empty() {
            let mut targets = Vec::new();
            if i > 0 {
                let prev = &spans[i - 1];
                let last = seconds(prev.end - prev.start - 1);
                let pose = avatar_thumbnails(&ffmpeg, prev.path, last, 1);
                targets.push(((span.start - from) as usize, pose));
            }
            if let Some(next) = spans.get(i + 1) {
                let pose = avatar_thumbnails(&ffmpeg, next.path, 0.0, 1);
                targets.push(((span.end - from) as usize, pose));
            }
            phase = best_idle_phase(&idle_frames, &targets);
        }
        // Hold only outside speech. Frame zero of every spoken line stays at
        // its original start even when a provider returns a slightly short MP4.
        let lead = if span.idle { 0 } else { span.start - from };
        let source_len = if span.idle {
            len
        } else {
            span.end - span.start
        };
        filter.push_str(&format!(
            "[{input}]setpts=PTS-STARTPTS,fps=25,setsar=1,trim=start_frame={phase}:end_frame={},setpts=PTS-STARTPTS,\
             tpad=start_mode=clone:start={lead}:stop_mode=clone:stop=-1,trim=end_frame={len},\
             settb=1/25,setpts=N,format=yuv444p[s{i}];",
            phase as u64 + source_len
        ));
    }

    let mut current = "s0".to_owned();
    for (i, &(start, end)) in windows.iter().enumerate() {
        let next = i + 1;
        if end > start {
            // Smoothstep eases both ends of the dissolve without retiming video.
            let offset = seconds(start);
            let fade = seconds(end - start);
            filter.push_str(&format!(
                "[{current}][s{next}]xfade=transition=custom:expr=B+(A-B)*P*P*(3-2*P):duration={fade:.3}:offset={offset:.3}[m{i}];"
            ));
        } else {
            filter.push_str(&format!(
                "[{current}][s{next}]concat=n=2:v=1:a=0,fps=25,settb=1/25,setpts=N[m{i}];"
            ));
        }
        current = format!("m{i}");
    }
    filter.push_str(&format!("[{current}]format=yuv420p[vout]"));
    let total_d = seconds(total);

    let enc_args = select_scrub_h264_encoder_args(&ffmpeg);
    cmd.args(["-filter_complex", &filter, "-map", "[vout]"])
        .args(&enc_args)
        .args([
            "-pix_fmt",
            "yuv420p",
            "-an",
            "-movflags",
            "+faststart",
            "-t",
        ])
        .arg(format!("{total_d:.3}"))
        .arg(out_mp4);
    let out = cmd.output()?;
    if !out.status.success() || !out_mp4.is_file() {
        bail!(
            "FFmpeg multi-cue avatar composition failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Full atomic per-clip multi-cue AI Avatar Timeline pipeline shared by BOTH the fullscreen
/// `Avatar Script Timeline` desktop modal AND the MCP `generateAvatarTimeline` tool:
/// 1. Clones voice once (cached on `AvatarProfile`),
/// 2. Synthesizes each timed speech cue WAV & resolves exact non-overlapping `[startSec..endSec]`,
/// 3. Ensures the profile's reusable silent `idle_loop.mp4` exists once transparently,
/// 4. Renders every speech cue through the silence-aware multi-chunk stitcher,
/// 5. Composes a single clip-length scrub-normalized MP4 (`-g 12 -bf 0`) + sample-accurate WAV!
pub fn generate_avatar_timeline(
    config_dir: &Path,
    api_key: &str,
    req: &GenerateAvatarTimelineRequest,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&str),
) -> Result<GeneratedAvatarTimelineOutcome> {
    if api_key.trim().is_empty() {
        bail!("Missing fal.ai API key — add your key in AI Settings -> Voice & Lip-Sync");
    }
    let mut raw_cues: Vec<AvatarTimelineCueInput> = req
        .segments
        .iter()
        .filter(|s| !s.text.trim().is_empty())
        .map(|s| AvatarTimelineCueInput {
            start_sec: s.start_sec.max(0.0),
            text: s.text.trim().to_owned(),
        })
        .collect();
    if raw_cues.is_empty() {
        bail!("Add at least one non-empty speech cue first");
    }
    raw_cues.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));

    let mut profile = load_avatar_profile(config_dir);
    let portrait_path = profile
        .portrait_path
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "My Avatar has no portrait photo yet — open AI Settings -> Voice & Lip-Sync to record a 10s video"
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

    // Step 1: Resolve voice model + clone once if needed.
    let has_sample = profile.has_voice_sample();
    let voice_model = if has_sample {
        req.voice_model
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_FAL_VOICE_MODEL_ID)
            .to_owned()
    } else {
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
            on_progress("[2/5] Voice ready (cached) · Synthesizing speech cues…");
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

    // Step 2: Synthesize each cue WAV & resolve exact non-overlapping `[start_sec..end_sec]`.
    let n_cues = raw_cues.len();
    let mut synth_cues: Vec<(f64, f64, String, PathBuf)> = Vec::with_capacity(n_cues);
    let mut prev_end = 0.0_f64;
    for (idx, cue) in raw_cues.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            bail!("Avatar generation cancelled");
        }
        on_progress(&format!(
            "[2/5] Synthesizing cue {}/{n_cues}…",
            idx + 1
        ));
        let tts = synthesize_tts_take_with_options(
            config_dir,
            "fal",
            &effective_voice,
            &cue.text,
            api_key,
            Some(&voice_model),
            Some(lang),
            cancel,
        )?;
        let dur = tts.duration_sec.max(0.5);
        let start = if idx == 0 {
            cue.start_sec.max(0.0)
        } else {
            cue.start_sec.max(prev_end + 0.15)
        };
        prev_end = start + dur;
        synth_cues.push((start, dur, cue.text.clone(), tts.file_path));
    }

    let out_dir = config_dir.join("tts_cache");
    fs::create_dir_all(&out_dir)?;

    // Step 3: Ensure reusable silent Idle Loop exists once transparently ($0 on subsequent runs).
    let idle_loop_opt = if profile.has_idle_loop() {
        profile.idle_loop_path.as_deref().map(PathBuf::from)
    } else {
        on_progress("[3/5] Generating reusable Idle Loop (once)…");
        match ensure_avatar_idle_loop(
            config_dir,
            api_key,
            Some(&avatar_model),
            Some(&requested_res),
            cancel,
            &mut |p| on_progress(&format!("[3/5] Idle Loop (once) · {p}")),
        ) {
            Ok(p) => Some(p),
            Err(err) if cancel.load(Ordering::Relaxed) => return Err(err),
            Err(err) => {
                eprintln!("[avatar_store] optional idle loop generation skipped: {err:#}");
                None
            }
        }
    };

    let style_prompt = req
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let p = profile.style_prompt.trim();
            (!p.is_empty()).then_some(p)
        });

    // Step 4: Render each speech cue via our silence-aware multi-chunk stitcher.
    let mut rendered_cues: Vec<(f64, f64, PathBuf)> = Vec::with_capacity(n_cues);
    let mut temp_videos: Vec<PathBuf> = Vec::new();
    for (idx, (start, dur, _, wav_path)) in synth_cues.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            for f in &temp_videos {
                let _ = fs::remove_file(f);
            }
            bail!("Avatar generation cancelled");
        }
        let cue_mp4 = out_dir.join(format!(
            "{}_q{}.mp4",
            next_unique_id("avatar_cue"),
            idx + 1
        ));
        let prefix = if n_cues > 1 {
            format!("Cue {}/{n_cues} ·", idx + 1)
        } else {
            String::new()
        };
        if let Err(err) = render_stitched_avatar_video(
            &out_dir,
            api_key,
            &avatar_model,
            &requested_res,
            &portrait_path,
            wav_path,
            style_prompt,
            format!("[3/5] {prefix}").trim(),
            format!("[4/5] {prefix}").trim(),
            format!("[5/5] {prefix}").trim(),
            &cue_mp4,
            cancel,
            on_progress,
        ) {
            for f in &temp_videos {
                let _ = fs::remove_file(f);
            }
            return Err(err);
        }
        temp_videos.push(cue_mp4.clone());
        rendered_cues.push((*start, *dur, cue_mp4));
    }

    // Step 5: Compose full clip-length timeline MP4 + sample-accurate master WAV.
    on_progress("[5/5] Composing timeline video with Idle Loops…");
    let total_dur = req.target_duration_sec.max(prev_end).max(0.5);
    let final_mp4 = out_dir.join(format!("{}.mp4", next_unique_id("avatar_timeline")));
    let final_wav = out_dir.join(format!("{}.wav", next_unique_id("avatar_timeline")));

    let audio_inputs: Vec<(f64, PathBuf)> = synth_cues
        .iter()
        .map(|(s, _, _, w)| (*s, w.clone()))
        .collect();
    let final_dur = compose_multi_cue_avatar_audio_wav(&audio_inputs, total_dur, &final_wav)?;
    let vid_res = compose_multi_cue_avatar_video(
        &rendered_cues,
        idle_loop_opt.as_deref(),
        final_dur,
        &final_mp4,
    );
    for f in &temp_videos {
        let _ = fs::remove_file(f);
    }
    vid_res?;

    let resolved_cues = synth_cues
        .into_iter()
        .map(|(start, dur, text, _)| AvatarTimelineCueResolved {
            start_sec: start,
            end_sec: start + dur,
            text,
        })
        .collect();

    Ok(GeneratedAvatarTimelineOutcome {
        video_path: final_mp4,
        audio_path: final_wav,
        duration_sec: final_dur,
        cues: resolved_cues,
        avatar_model,
        resolution: requested_res,
        voice_model,
        used_cloned_voice,
        idle_loop_path: idle_loop_opt,
    })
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
                "My Avatar has no portrait photo yet — open AI Settings -> Voice & Lip-Sync to record a 10s video"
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

    let out_dir = config_dir.join("tts_cache");
    fs::create_dir_all(&out_dir)?;

    // Transparent one-time Idle Loop creation: if the profile has no `idle_loop.mp4` yet, build it
    // once now so pauses and tail padding stay naturally alive across all future generations ($0).
    let idle_loop_opt = if profile.has_idle_loop() {
        profile.idle_loop_path.as_deref().map(PathBuf::from)
    } else {
        on_progress("[3/5] Generating reusable Idle Loop (once)…");
        match ensure_avatar_idle_loop(
            config_dir,
            api_key,
            Some(&avatar_model),
            Some(&requested_res),
            cancel,
            &mut |p| on_progress(&format!("[3/5] Idle Loop (once) · {p}")),
        ) {
            Ok(p) => Some(p),
            Err(err) if cancel.load(Ordering::Relaxed) => return Err(err),
            Err(err) => {
                eprintln!("[avatar_store] optional idle loop generation skipped: {err:#}");
                None
            }
        }
    };

    if cancel.load(Ordering::Relaxed) {
        bail!("Avatar generation cancelled");
    }

    let style_prompt = req
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let p = profile.style_prompt.trim();
            (!p.is_empty()).then_some(p)
        });

    let speech_video_path = out_dir.join(format!("{}.mp4", next_unique_id("avatar_clip")));
    render_stitched_avatar_video(
        &out_dir,
        api_key,
        &avatar_model,
        &requested_res,
        &portrait_path,
        &tts_out.file_path,
        style_prompt,
        "[3/5]",
        "[4/5]",
        "[5/5]",
        &speech_video_path,
        cancel,
        on_progress,
    )?;

    // If targeting a longer clip and we have the reusable Idle Loop, seamlessly pad the tail so
    // the avatar breathes naturally until the end of the clip instead of freezing dead.
    let mut final_video_path = speech_video_path.clone();
    let mut final_audio_path = tts_out.file_path.clone();
    let mut final_dur_sec = dur_sec;
    if let (Some(target_dur), Some(idle_path)) = (req.target_duration_sec, idle_loop_opt.as_deref())
    {
        if target_dur > dur_sec + 0.35 && idle_path.is_file() && find_ffmpeg_binary().is_some() {
            on_progress("[5/5] Composing Idle Loop tail to match clip duration…");
            let padded_mp4 = out_dir.join(format!("{}_padded.mp4", next_unique_id("avatar_clip")));
            let padded_wav = out_dir.join(format!("{}_padded.wav", next_unique_id("avatar_audio")));
            if pad_avatar_video_with_idle_loop(
                &speech_video_path,
                idle_path,
                dur_sec,
                0.0,
                target_dur,
                &padded_mp4,
            )
            .is_ok()
                && pad_wav_with_silence(&tts_out.file_path, 0.0, target_dur, &padded_wav).is_ok()
            {
                let _ = fs::remove_file(&speech_video_path);
                final_video_path = padded_mp4;
                final_audio_path = padded_wav;
                final_dur_sec = target_dur;
            }
        }
    }

    Ok(GeneratedAvatarClipOutcome {
        video_path: final_video_path,
        audio_path: final_audio_path,
        duration_sec: final_dur_sec,
        speech_duration_sec: dur_sec,
        avatar_model,
        resolution: requested_res,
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
                "My Avatar has no portrait photo yet — open AI Settings -> Voice & Lip-Sync to record a 10s video"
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

    // Transparent one-time Idle Loop creation when not cached yet on the avatar profile.
    if !profile.has_idle_loop() {
        on_progress("[2/4] Generating reusable Idle Loop (once)…");
        if let Err(err) = ensure_avatar_idle_loop(
            config_dir,
            api_key,
            Some(&avatar_model),
            Some(&requested_res),
            cancel,
            &mut |p| on_progress(&format!("[2/4] Idle Loop (once) · {p}")),
        ) {
            if cancel.load(Ordering::Relaxed) {
                return Err(err);
            }
            eprintln!("[avatar_store] optional idle loop generation skipped: {err:#}");
        }
    }
    if cancel.load(Ordering::Relaxed) {
        bail!("Avatar generation cancelled");
    }

    let style_prompt = prompt_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let p = profile.style_prompt.trim();
            (!p.is_empty()).then_some(p)
        });

    let video_path = cache_dir.join(format!("{}.mp4", next_unique_id("avatar_cam")));
    render_stitched_avatar_video(
        &cache_dir,
        api_key,
        &avatar_model,
        &requested_res,
        &portrait_path,
        &wav_path,
        style_prompt,
        "[2/4]",
        "[3/4]",
        "[4/4]",
        &video_path,
        cancel,
        on_progress,
    )?;

    Ok(GeneratedAvatarClipOutcome {
        video_path,
        audio_path: wav_path,
        duration_sec: dur_sec,
        speech_duration_sec: dur_sec,
        avatar_model,
        resolution: requested_res,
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

    #[test]
    fn round25_model_limits_silence_aware_chunking_and_wav_padding() {
        let dir = temp_dir("r25_wav");

        // 1. Provider duration ceilings preserve 1080p via chunking instead of silent downgrade
        assert_eq!(avatar_model_max_chunk_sec("omnihuman-v1.5", "1080p"), 26.0);
        assert_eq!(avatar_model_max_chunk_sec("omnihuman-v1.5", "720p"), 55.0);
        assert_eq!(avatar_model_max_chunk_sec("creatify-aurora", "1080p"), 55.0);
        assert_eq!(avatar_model_max_chunk_sec("kling-avatar-v2-pro", "1080p"), 270.0);

        // 2. Build a 40s PCM16 WAV with constant speech energy everywhere EXCEPT a silent pause
        //    at [20.0s .. 21.2s]: silence-aware chunking (max 26s) MUST split inside [20.0 .. 21.2]!
        let sr = 16_000u32;
        let total_frames = (sr * 40) as usize;
        let mut pcm = Vec::with_capacity(total_frames * 2);
        for f in 0..total_frames {
            let t = f as f64 / f64::from(sr);
            let sample: i16 = if (20.0..=21.2).contains(&t) {
                0
            } else {
                ((t * 440.0 * std::f64::consts::TAU).sin() * 14_000.0) as i16
            };
            pcm.extend_from_slice(&sample.to_le_bytes());
        }
        let long_wav = dir.join("long_speech.wav");
        write_pcm16_wav(&long_wav, sr, 1, &pcm).unwrap();
        let bytes = fs::read(&long_wav).unwrap();
        let chunks = plan_silence_aware_chunks(&bytes, 26.0);
        assert_eq!(chunks.len(), 2, "40s WAV under 26s limit splits into 2 chunks: {chunks:?}");
        assert!(
            chunks[0].1 >= 19.95 && chunks[0].1 <= 21.25,
            "chunk boundary must land inside the natural [20.0..21.2] silence gap, got {:.2}s",
            chunks[0].1
        );
        assert!((chunks[1].0 - chunks[0].1).abs() < 1e-6);
        assert!((chunks[1].1 - 40.0).abs() < 0.05);

        // 3. Pure-Rust WAV slicing & silence padding preserve exact timing
        let sliced = dir.join("slice.wav");
        let sliced_dur = slice_wav_range_sec(&long_wav, 0.0, 2.0, &sliced).unwrap();
        assert!((sliced_dur - 2.0).abs() < 0.02);

        let padded = dir.join("padded.wav");
        let padded_dur = pad_wav_with_silence(&sliced, 1.0, 5.0, &padded).unwrap();
        assert!((padded_dur - 5.0).abs() < 0.02);
        let pad_bytes = fs::read(&padded).unwrap();
        let (psr, pch, pdata) = parse_pcm16_wav(&pad_bytes).unwrap();
        assert_eq!(psr, sr);
        assert_eq!(pch, 1);
        // Leading [0..0.95s] must be silent, speech [1.1..2.9s] non-zero, tail [3.1..4.9s] silent.
        let sample_at = |sec: f64| -> i16 {
            let idx = (sec * f64::from(psr)) as usize * 2;
            i16::from_le_bytes([pdata[idx], pdata[idx + 1]])
        };
        assert_eq!(sample_at(0.5), 0);
        assert_ne!(sample_at(1.5005), 0);
        assert_eq!(sample_at(4.0), 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn round25_ffmpeg_scrub_normalize_stitch_ping_pong_and_idle_pad() {
        let Some(ffmpeg) = find_ffmpeg_binary() else {
            return;
        };
        let dir = temp_dir("r25_ffmpeg");
        let raw1 = dir.join("raw1.mp4");
        let raw2 = dir.join("raw2.mp4");
        let wav = dir.join("master.wav");
        write_silent_pcm16_wav(&wav, 4.0, 48_000).unwrap();

        // Synthesize two tiny 2s test videos via FFmpeg (single-keyframe GOP like fal.ai output)
        let enc = select_scrub_h264_encoder_args(&ffmpeg);
        for (out, color) in [(&raw1, "blue"), (&raw2, "orange")] {
            let mut c = std::process::Command::new(&ffmpeg);
            configure_hidden_command(&mut c);
            let st = c
                .args([
                    "-y",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("color=c={color}:s=320x180:r=25:d=2.0"),
                ])
                .args(&enc)
                .args(["-pix_fmt", "yuv420p", "-an"])
                .arg(out)
                .status()
                .unwrap();
            assert!(st.success(), "failed to synthesize test video {}", out.display());
        }

        // 1. Scrub normalization produces valid faststart MP4
        let norm = dir.join("norm.mp4");
        normalize_video_for_scrubbing(&raw1, &norm).unwrap();
        assert!(fs::metadata(&norm).unwrap().len() > 512);

        // 2. Last-frame extraction works for chunk chaining
        let last_png = dir.join("last.png");
        extract_last_frame_png(&ffmpeg, &raw1, &last_png).unwrap();
        assert!(fs::metadata(&last_png).unwrap().len() > 256);

        // 3. Multi-chunk stitch with continuous master WAV succeeds
        let stitched = dir.join("stitched.mp4");
        stitch_video_chunks_with_audio(&[raw1.clone(), raw2.clone()], &wav, &stitched).unwrap();
        assert!(fs::metadata(&stitched).unwrap().len() > 1024);

        // 4. Ping-pong Idle Loop builds cleanly and pads speech video to exact target duration
        let idle_loop = dir.join("idle_loop.mp4");
        make_ping_pong_idle_loop(&raw2, &idle_loop).unwrap();
        assert!(fs::metadata(&idle_loop).unwrap().len() > 512);

        let padded_vid = dir.join("padded_vid.mp4");
        pad_avatar_video_with_idle_loop(&raw1, &idle_loop, 2.0, 0.0, 4.5, &padded_vid).unwrap();
        assert!(fs::metadata(&padded_vid).unwrap().len() > 1024);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn idle_phase_matches_both_poses_across_the_loop_boundary() {
        let samples = [20, 90, 92, 230].map(|level| [level; THUMB_BYTES]);
        let targets = [(0, vec![90; THUMB_BYTES]), (2, vec![20; THUMB_BYTES])];
        assert_eq!(best_idle_phase(samples.as_flattened(), &targets), 2);
        assert_eq!(best_idle_phase(&[], &targets), 0);
        assert_eq!(best_idle_phase(samples.as_flattened(), &[]), 0);
    }

    #[test]
    fn round26_multi_cue_avatar_timeline_audio_video_and_estimator() {
        let dir = temp_dir("r26_multi_cue");

        // 1. Speech duration estimator scales monotonically with text length
        let d_empty = estimate_speech_duration_sec("");
        let d_short = estimate_speech_duration_sec("Hello world");
        let d_long = estimate_speech_duration_sec(
            "Welcome to OpenScreen native studio where you can arrange multiple talking avatar cues on a dedicated clip timeline with automatic idle loops in between.",
        );
        assert!(d_empty >= 0.8);
        assert!(d_short > d_empty || d_short >= 1.0);
        assert!(
            d_long > d_short + 4.0,
            "longer script must estimate meaningfully longer duration: short={d_short:.2}s long={d_long:.2}s"
        );

        // 2. Sample-accurate pure-Rust multi-cue WAV mixer: Cue 1 at [1.0..2.0], Cue 2 at [3.5..4.5], total 5.5s
        let sr = 48_000u32;
        let make_tone_wav = |path: &Path, freq: f64, sec: f64| {
            let frames = (sec * f64::from(sr)) as usize;
            let mut pcm = Vec::with_capacity(frames * 2);
            for f in 0..frames {
                let t = f as f64 / f64::from(sr);
                let s = ((t * freq * std::f64::consts::TAU).sin() * 14_000.0) as i16;
                pcm.extend_from_slice(&s.to_le_bytes());
            }
            write_pcm16_wav(path, sr, 1, &pcm).unwrap();
        };
        let wav1 = dir.join("cue1.wav");
        let wav2 = dir.join("cue2.wav");
        make_tone_wav(&wav1, 440.0, 1.0);
        make_tone_wav(&wav2, 660.0, 1.0);

        let master_wav = dir.join("master.wav");
        let out_dur = compose_multi_cue_avatar_audio_wav(
            &[(1.0, wav1.clone()), (3.5, wav2.clone())],
            5.5,
            &master_wav,
        )
        .unwrap();
        assert!((out_dur - 5.5).abs() < 0.05);
        let bytes = fs::read(&master_wav).unwrap();
        let (msr, mch, mdata) = parse_pcm16_wav(&bytes).unwrap();
        assert_eq!(msr, 48_000);
        assert_eq!(mch, 1);
        let energy_at = |sec: f64| -> i32 {
            let base = (sec * f64::from(msr)) as usize * 2;
            (0..64)
                .map(|k| {
                    let i = base + k * 2;
                    i16::from_le_bytes([mdata[i], mdata[i + 1]]).unsigned_abs() as i32
                })
                .max()
                .unwrap_or(0)
        };
        assert_eq!(energy_at(0.4), 0, "leading Idle gap [0..1.0] must be silent");
        assert!(energy_at(1.5) > 5_000, "Cue 1 [1.0..2.0] must carry audible tone");
        assert_eq!(energy_at(2.7), 0, "middle Idle gap [2.0..3.5] must be silent");
        assert!(energy_at(4.0) > 5_000, "Cue 2 [3.5..4.5] must carry audible tone");
        assert_eq!(energy_at(5.1), 0, "trailing Idle gap [4.5..5.5] must be silent");

        // 3. Real FFmpeg 6/7/8 multi-cue composition with Idle Loop before, between, and after cues
        if let Some(ffmpeg) = find_ffmpeg_binary() {
            let enc = select_scrub_h264_encoder_args(&ffmpeg);
            let cue1_mp4 = dir.join("cue1.mp4");
            let cue2_mp4 = dir.join("cue2.mp4");
            let idle_mp4 = dir.join("idle.mp4");
            for (out, color, dur) in [
                (&cue1_mp4, "black", "1.0"),
                (&cue2_mp4, "white", "1.0"),
                (&idle_mp4, "gray", "1.5"),
            ] {
                let mut c = std::process::Command::new(&ffmpeg);
                configure_hidden_command(&mut c);
                let st = c
                    .args([
                        "-y",
                        "-hide_banner",
                        "-loglevel",
                        "error",
                        "-f",
                        "lavfi",
                        "-i",
                        &format!("color=c={color}:s=320x180:r=25:d={dur}"),
                    ])
                    .args(&enc)
                    .args(["-pix_fmt", "yuv420p", "-an"])
                    .arg(out)
                    .status()
                    .unwrap();
                assert!(st.success(), "failed to synthesize {}", out.display());
            }
            let composed = dir.join("composed_timeline.mp4");
            compose_multi_cue_avatar_video(
                &[(1.0, 1.0, cue1_mp4.clone()), (3.5, 1.0, cue2_mp4.clone())],
                Some(&idle_mp4),
                5.5,
                &composed,
            )
            .unwrap();
            assert!(
                fs::metadata(&composed).unwrap().len() > 1024,
                "composed multi-cue avatar video must be non-empty"
            );

            // Read the decoded luma, not just the container size. The second line
            // touches the first, the third follows the studio's minimum 150 ms gap.
            let joined = dir.join("joined.mp4");
            compose_multi_cue_avatar_video(
                &[
                    (0.4, 1.0, cue1_mp4.clone()),
                    (1.4, 1.0, cue2_mp4.clone()),
                    (2.55, 1.0, cue1_mp4.clone()),
                ],
                Some(&idle_mp4),
                4.0,
                &joined,
            )
            .unwrap();
            let read_luma = |file: &Path| {
                let mut decode = std::process::Command::new(&ffmpeg);
                configure_hidden_command(&mut decode);
                let decoded = decode
                    .args(["-v", "error", "-i"])
                    .arg(file)
                    .args(["-vf", "scale=1:1,format=gray", "-f", "rawvideo", "-"])
                    .output()
                    .unwrap();
                assert!(
                    decoded.status.success(),
                    "{}",
                    String::from_utf8_lossy(&decoded.stderr)
                );
                decoded.stdout
            };
            let y = read_luma(&joined);
            assert_eq!(y.len(), 100, "transitions must not shorten the timeline");
            for (at, expected) in [
                (0, 128),
                (10, 45),
                (20, 0),
                (35, 189),
                (50, 255),
                (62, 66),
                (75, 0),
                (89, 45),
                (99, 128),
            ] {
                // Limited-range YUV and full-range grayscale can differ by 16 levels.
                assert!(y[at].abs_diff(expected) <= 17, "frame {at}: {y:?}");
            }
            for at in [10, 35, 62, 89] {
                let ramp = match at {
                    // Range conversion can clip the outermost fade sample to black.
                    10 => &y[7..=11],
                    89 => &y[88..=92],
                    _ => &y[at - 2..=at + 1],
                };
                assert!(
                    ramp.windows(2).all(|p| if at == 10 || at == 62 {
                        p[0].saturating_sub(p[1]) > 5
                    } else {
                        p[1].saturating_sub(p[0]) > 5
                    }),
                    "frame {at}: {ramp:?}"
                );
            }

            // Idle generation is optional. Even a source that is half a second
            // short must not bring the next cue forward or lose the final hold.
            let fallback = dir.join("no_idle.mp4");
            compose_multi_cue_avatar_video(
                &[(0.2, 1.5, cue1_mp4), (2.4, 1.0, cue2_mp4)],
                None,
                4.0,
                &fallback,
            )
            .unwrap();
            let y = read_luma(&fallback);
            assert_eq!(y.len(), 100);
            assert!(y[55] < 12 && y[60] > 240 && y[99] > 240, "{y:?}");
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
