//! Local recognition for the native app and headless transcript tools.
use anyhow::{ensure, Context, Result};
use openscreen_core::narration::recording::{self, Heard};
use openscreen_core::stt::{SttPhraseSegment, SILERO_VAD_MODEL, WHISPER_MODEL};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// `whisper-stt-server` hardcodes `WHISPER_AHEADS_SMALL` DTW alignment heads
/// (`electron/native/whisper-stt/src/main.cpp`). Non-Small checkpoints (Tiny,
/// Base, Medium, Large, or English-only `.en`) have incompatible layer/head
/// layouts and fail the DTW guardrail with HTTP 500.
pub fn is_dtw_safe_whisper_model_name(name_or_path: &str) -> bool {
    let file_name = Path::new(name_or_path.trim())
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_else(|| name_or_path.trim());
    let low = file_name.to_ascii_lowercase();
    if low.contains("silero") || !low.ends_with(".bin") {
        return false;
    }
    low == "ggml-small.bin" || low.starts_with("ggml-small-")
}

/// Resolve a user's `whisper_model` setting (or explicit filename/path hint)
/// into a DTW-safe `ggml-small*.bin` filename. Incompatible names (`Tiny`,
/// `Base`, `Medium`, `Large`, `ggml-base.bin`, etc.) are safely mapped to the
/// canonical pinned `WHISPER_MODEL.file` (`ggml-small-q8_0.bin`).
pub fn resolve_preferred_whisper_model_hint(configured_model: Option<&str>) -> String {
    let Some(raw) = configured_model.map(str::trim).filter(|s| !s.is_empty()) else {
        return WHISPER_MODEL.file.to_string();
    };
    let file_name = Path::new(raw)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(raw)
        .trim();
    if is_dtw_safe_whisper_model_name(file_name) {
        return file_name.to_string();
    }
    let low = file_name.to_ascii_lowercase();
    if low == "small"
        || low == "ggml-small"
        || low == "small-q8_0"
        || low == "whisper-small-q8_0"
        || low == "whisper-small"
    {
        return WHISPER_MODEL.file.to_string();
    }
    // Support short quantized small aliases like `small-q5_1` -> `ggml-small-q5_1.bin`.
    if let Some(suffix) = low
        .strip_prefix("ggml-small-")
        .or_else(|| low.strip_prefix("small-"))
    {
        if !suffix.is_empty() && !suffix.contains("silero") {
            let candidate = if suffix.ends_with(".bin") {
                format!("ggml-small-{suffix}")
            } else {
                format!("ggml-small-{suffix}.bin")
            };
            if is_dtw_safe_whisper_model_name(&candidate) {
                return candidate;
            }
        }
    }
    WHISPER_MODEL.file.to_string()
}

fn push_unique_dir(dirs: &mut Vec<PathBuf>, dir: PathBuf) {
    if !dirs.iter().any(|existing| existing == &dir) {
        dirs.push(dir);
    }
}

#[cfg(any(target_os = "linux", test))]
fn linux_xdg_stt_search_dirs(
    xdg_config_home: Option<&str>,
    xdg_data_home: Option<&str>,
    home: Option<&str>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut add_root = |root: PathBuf| {
        push_unique_dir(
            &mut dirs,
            root.join("stt-models").join(WHISPER_MODEL.cache_dir),
        );
        push_unique_dir(&mut dirs, root.join("stt-models"));
    };

    if let Some(xdg_cfg) = xdg_config_home.map(str::trim).filter(|s| !s.is_empty()) {
        add_root(PathBuf::from(xdg_cfg).join("openscreen"));
    }
    if let Some(h) = home.map(str::trim).filter(|s| !s.is_empty()) {
        add_root(PathBuf::from(h).join(".config").join("openscreen"));
    }
    if let Some(xdg_data) = xdg_data_home.map(str::trim).filter(|s| !s.is_empty()) {
        add_root(PathBuf::from(xdg_data).join("openscreen"));
    }
    if let Some(h) = home.map(str::trim).filter(|s| !s.is_empty()) {
        add_root(
            PathBuf::from(h)
                .join(".local")
                .join("share")
                .join("openscreen"),
        );
    }
    dirs
}

fn base_whisper_search_dirs(config_or_models_dir: &Path) -> Vec<PathBuf> {
    let stt_root = crate::settings_store::default_stt_models_dir(config_or_models_dir);
    let mut dirs = Vec::new();
    push_unique_dir(&mut dirs, stt_root.join(WHISPER_MODEL.cache_dir));
    push_unique_dir(&mut dirs, stt_root);
    push_unique_dir(&mut dirs, config_or_models_dir.join("models"));
    push_unique_dir(&mut dirs, config_or_models_dir.to_path_buf());
    if let Some(parent) = config_or_models_dir.parent() {
        push_unique_dir(
            &mut dirs,
            parent.join("stt-models").join(WHISPER_MODEL.cache_dir),
        );
        push_unique_dir(&mut dirs, parent.join("stt-models"));
    }
    dirs
}

#[cfg(any(target_os = "linux", test))]
fn whisper_search_dirs_with_xdg(
    config_or_models_dir: &Path,
    xdg_config_home: Option<&str>,
    xdg_data_home: Option<&str>,
    home: Option<&str>,
) -> Vec<PathBuf> {
    let mut dirs = base_whisper_search_dirs(config_or_models_dir);
    for extra in linux_xdg_stt_search_dirs(xdg_config_home, xdg_data_home, home) {
        push_unique_dir(&mut dirs, extra);
    }
    dirs
}

fn whisper_search_dirs(config_or_models_dir: &Path) -> Vec<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let xdg_cfg = std::env::var("XDG_CONFIG_HOME").ok();
        let xdg_data = std::env::var("XDG_DATA_HOME").ok();
        let home = std::env::var("HOME").ok();
        whisper_search_dirs_with_xdg(
            config_or_models_dir,
            xdg_cfg.as_deref(),
            xdg_data.as_deref(),
            home.as_deref(),
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        base_whisper_search_dirs(config_or_models_dir)
    }
}

fn discover_local_whisper_model_in_dirs(
    dirs: &[PathBuf],
    configured_model: Option<&str>,
) -> Option<PathBuf> {
    if let Some(raw) = configured_model.map(str::trim).filter(|s| !s.is_empty()) {
        let direct = Path::new(raw);
        if direct.is_file() && is_dtw_safe_whisper_model_name(raw) {
            return Some(direct.to_path_buf());
        }
    }

    let preferred = resolve_preferred_whisper_model_hint(configured_model);

    for dir in dirs {
        let cand = dir.join(&preferred);
        if cand.is_file() && is_dtw_safe_whisper_model_name(&preferred) {
            return Some(cand);
        }
    }

    if !preferred.eq_ignore_ascii_case(WHISPER_MODEL.file) {
        for dir in dirs {
            let cand = dir.join(WHISPER_MODEL.file);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut matches = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(is_dtw_safe_whisper_model_name)
            {
                matches.push(path);
            }
        }
        matches.sort();
        if let Some(first) = matches.into_iter().next() {
            return Some(first);
        }
    }
    None
}

/// Discover a DTW-safe `ggml-small*.bin` model across BOTH
/// `<config>/stt-models/whisper-ggml/` AND `<config>/stt-models/` (plus legacy
/// fallback dirs, and on Linux all standard XDG config/data `openscreen/stt-models`
/// directories). Never returns an incompatible Tiny/Base/Medium/Large model.
pub fn discover_local_whisper_model(
    config_or_models_dir: &Path,
    configured_model: Option<&str>,
) -> Option<PathBuf> {
    let dirs = whisper_search_dirs(config_or_models_dir);
    discover_local_whisper_model_in_dirs(&dirs, configured_model)
}

/// Discover an installed Silero VAD `.bin` model across `config_or_models_dir` and
/// the same Linux XDG `openscreen/stt-models` fallback directories used for Whisper.
pub fn discover_local_vad_model(config_or_models_dir: &Path) -> Option<PathBuf> {
    if let Some(existing) = crate::settings_store::resolve_installed_vad_model(config_or_models_dir) {
        return Some(existing);
    }
    for dir in whisper_search_dirs(config_or_models_dir) {
        let cand = dir.join(SILERO_VAD_MODEL.file);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

/// Return `true` when at least one DTW-safe local Whisper model (`ggml-small*.bin`)
/// is already installed under `config_or_models_dir` (or platform fallback dirs).
/// Interactive callers use this to gate the first-time ~265 MB model download behind
/// an explicit user confirmation prompt (#1733).
pub fn has_any_installed_whisper_model(config_or_models_dir: &Path) -> bool {
    discover_local_whisper_model(config_or_models_dir, None).is_some()
}

/// Approximate combined download size in bytes for the canonical Whisper Small +
/// Silero VAD models (`WHISPER_MODEL` + `SILERO_VAD_MODEL`).
pub const fn stt_model_download_bytes() -> u64 {
    WHISPER_MODEL.approximate_bytes + SILERO_VAD_MODEL.approximate_bytes
}

/// Approximate combined download size in rounded decimal megabytes (~265 MB) for the
/// canonical Whisper Small + Silero VAD models, for opt-in download confirmation prompts (#1733).
pub const fn stt_model_download_size_mb() -> u64 {
    (stt_model_download_bytes() + 500_000) / 1_000_000
}

/// Ensure a DTW-safe Whisper Small model (and Silero VAD model) are present on
/// disk before spawning `whisper-stt-server`. On a fresh install (or when only
/// incompatible Tiny/Base/Medium models are present), downloads the pinned
/// `ggml-small-q8_0.bin` and `ggml-silero-v6.2.0.bin` with SHA-256 verification
/// into `<config>/stt-models/whisper-ggml/`. Interactive UI callers should check
/// [`has_any_installed_whisper_model`] and confirm [`stt_model_download_size_mb`]
/// with the user before triggering a first-time download.
pub fn ensure_local_stt_models(
    config_dir: &Path,
    configured_model: Option<&str>,
    cancel: &AtomicBool,
) -> Result<(PathBuf, Option<PathBuf>)> {
    use crate::settings_store as cfg;

    let stt_root = cfg::default_stt_models_dir(config_dir);
    let whisper_path = if let Some(existing) =
        discover_local_whisper_model(config_dir, configured_model)
    {
        existing
    } else {
        let whisper_dest = stt_root
            .join(WHISPER_MODEL.cache_dir)
            .join(WHISPER_MODEL.file);
        cfg::download_stt_model_spec(&WHISPER_MODEL, &whisper_dest, cancel, &mut |_, _, _| {})
            .with_context(|| {
                format!(
                    "Failed to auto-download canonical Whisper model {}",
                    WHISPER_MODEL.file
                )
            })?;
        whisper_dest
    };

    let vad_path = if let Some(existing_vad) = discover_local_vad_model(config_dir) {
        Some(existing_vad)
    } else {
        let vad_dest = stt_root
            .join(SILERO_VAD_MODEL.cache_dir)
            .join(SILERO_VAD_MODEL.file);
        match cfg::download_stt_model_spec(&SILERO_VAD_MODEL, &vad_dest, cancel, &mut |_, _, _| {})
        {
            Ok(()) => Some(vad_dest),
            Err(err) if cancel.load(Ordering::Relaxed) => return Err(err),
            Err(_) => None,
        }
    };

    Ok((whisper_path, vad_path))
}

/// Pipe output is not seekable. FFmpeg normally writes 0xffffffff as the
/// RIFF and data lengths there. The local decoder uses these sizes to size
/// its buffers and would process hours of zeros on a six-second clip.
fn wav_for_whisper(pcm: &[u8]) -> Result<Vec<u8>> {
    // The chunk planner can merge a final tail of up to 15% into a 90 s chunk.
    ensure!(
        pcm.len().is_multiple_of(2) && pcm.len() <= 32_000 * 104,
        "Unexpected PCM length"
    );
    let bytes = u32::try_from(pcm.len())?;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(bytes + 36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&16_000u32.to_le_bytes());
    wav.extend_from_slice(&32_000u32.to_le_bytes());
    wav.extend_from_slice(b"\x02\0\x10\0data");
    wav.extend_from_slice(&bytes.to_le_bytes());
    wav.extend_from_slice(pcm);
    Ok(wav)
}

/// A fresh, private loopback server keeps raw media local. FFmpeg works in
/// bounded chunks, including when a long screen recording is imported.
fn recognize_segments(
    config_dir: &Path,
    path: &str,
    language: Option<&str>,
    prompt: Option<&str>,
    duration: Option<f64>,
) -> Result<(Option<String>, Vec<SttPhraseSegment>)> {
    use crate::{settings_store as cfg, transcript_ops};
    use openscreen_core::stt::{self, SttBackend, SttTransport};
    use std::{process::Command, sync::atomic::AtomicBool};
    ensure!(
        std::path::Path::new(path).is_file(),
        "Recording unavailable"
    );
    let speech = crate::take_sounds::speech_source(Path::new(path))?;
    let ffmpeg = cfg::find_ffmpeg_binary().context("FFmpeg unavailable")?;
    let cancel = AtomicBool::new(false);
    let settings = cfg::load_persisted_settings(config_dir);
    let configured_model = settings.tts_audio_config.whisper_model.trim();
    let configured_opt = (!configured_model.is_empty()).then_some(configured_model);
    let (whisper_model_path, _vad_model_path) =
        ensure_local_stt_models(config_dir, configured_opt, &cancel)?;
    let server = transcript_ops::spawn_managed_whisper_server(
        config_dir,
        Some(whisper_model_path.to_string_lossy().as_ref()),
        &cancel,
    )?;
    let transport = stt::TcpWhisperTransport::new("127.0.0.1", server.port);
    let mut segments = Vec::new();
    let mut detected = None;
    let duration = duration
        .filter(|v| v.is_finite() && *v > 0.)
        .context("Unknown audio duration")?;
    for (n, span) in stt::plan_audio_chunks(duration, 90.).iter().enumerate() {
        let dt = span.end_sec - span.start_sec;
        let mut command = Command::new(&ffmpeg);
        cfg::configure_hidden_command(&mut command);
        let output = command
            .args([
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-protocol_whitelist",
                "file",
                "-ss",
                &span.start_sec.to_string(),
                "-i",
            ])
            .arg(&speech)
            .args([
                "-t",
                &dt.to_string(),
                "-vn",
                "-ac",
                "1",
                "-ar",
                "16000",
                "-acodec",
                "pcm_s16le",
                "-f",
                "s16le",
                "pipe:1",
            ])
            .output()?;
        ensure!(
            output.status.success() && output.stdout.len() > 80,
            "Audio unavailable: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let raw = transport.infer(
            &wav_for_whisper(&output.stdout)?,
            "audio.wav",
            language,
            prompt,
        )?;
        let inferred = stt::normalize_whisper_inference(
            path.into(),
            if server.cpu_fallback {
                SttBackend::WhispercppCpu
            } else if cfg!(target_os = "macos") {
                SttBackend::WhispercppMetal
            } else {
                SttBackend::WhispercppVulkan
            },
            raw,
            None,
            Some(dt),
            Default::default(),
        );
        if detected.is_none() {
            detected = inferred.detected_language;
        }
        for (i, mut seg) in inferred.segments.into_iter().enumerate() {
            seg.id = format!("seg_{n}_{i}");
            seg.start_sec += span.start_sec;
            seg.end_sec += span.start_sec;
            for (j, word) in seg.words.iter_mut().enumerate() {
                word.id = format!("word_{n}_{i}_{j}");
                word.start_sec += span.start_sec;
                word.end_sec += span.start_sec;
            }
            segments.push(seg);
        }
    }
    ensure!(!segments.is_empty(), "No speech detected");
    Ok((detected, segments))
}

fn recording_duration(source: &Path) -> Result<f64> {
    ensure!(
        source.is_absolute() && source.is_file(),
        "Cannot locate the recording"
    );
    let probe = crate::media_probe::probe_media_metadata(source)
        .context("Cannot inspect the recording. Check local FFmpeg")?;
    ensure!(probe.has_audio, "No audio stream in the recording");
    if source
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("wav"))
    {
        // FFmpeg reports container duration to centiseconds. Use the same
        // sample-precise duration as a retained narration take.
        return crate::settings_store::measure_wav_duration_sec(&std::fs::read(source)?)
            .context("Invalid WAV recording");
    }
    probe.duration_sec.context("Unknown recording duration")
}

pub fn transcribe_file(
    config_dir: &Path,
    path: &str,
    language: Option<&str>,
    prompt: Option<&str>,
) -> Result<Value> {
    let duration = recording_duration(Path::new(path))?;
    let (detected, segments) =
        recognize_segments(config_dir, path, language, prompt, Some(duration))?;
    let text = segments
        .iter()
        .map(|s| s.text.trim())
        .collect::<Vec<_>>()
        .join(" ");
    Ok(json!({"text":text,"durationSec":duration,"detectedLanguage":detected,"segments":segments}))
}

/// Apply recognition to the occurrence captured when the worker started.
/// The media library and automatic import can explicitly target the source.
pub fn apply_recognition(
    doc: &mut openscreen_core::document::AxcutDocument,
    mut tr: openscreen_core::document::AxcutTranscript,
    clip_id: Option<&str>,
) -> Result<()> {
    use openscreen_core::{narration_clips::isolate_clip, timeline::sync_clip_words};
    ensure!(doc.assets.iter().any(|a| a.id == tr.asset_id), "Recording removed");
    if let Some(id) = clip_id {
        let clip = doc.timeline.clips.iter().find(|c| c.id == id).context("Clip removed")?;
        ensure!(clip.asset_id == tr.asset_id && clip.inserted_speech.is_none(), "Clip changed");
        ensure!(tr.words.iter().any(|w| {
            let mid = (w.start_sec + w.end_sec) * 0.5;
            clip.source_start_sec <= mid && mid < clip.resolved_source_end_sec()
        }), "No timed speech in this clip");
        tr.asset_id = isolate_clip(doc, id)?;
    }
    if let Some(old) = doc.transcripts.iter().find(|t| t.asset_id == tr.asset_id) {
        openscreen_core::stt::merge_preserved_word_edits(old, &mut tr);
    }
    for clip in &mut doc.timeline.clips {
        if clip.asset_id == tr.asset_id {
            sync_clip_words(clip, &tr);
        }
    }
    if doc.project.primary_asset_id.as_deref() == Some(&tr.asset_id) {
        doc.transcript = Some(tr.clone());
    }
    if let Some(asset) = doc.assets.iter_mut().find(|a| a.id == tr.asset_id) {
        asset.transcription_failure = None;
    }
    doc.transcripts.retain(|t| t.asset_id != tr.asset_id);
    doc.transcripts.push(tr);
    openscreen_core::stt::follow_voice(doc);
    Ok(())
}

/// Import recognition into just one occurrence. Re-transcribing edited text
/// would lose corrections and media requests, so it requires a fresh clip.
pub fn transcribe_clip(
    config_dir: &Path,
    doc: &mut openscreen_core::document::AxcutDocument,
    clip_id: &str,
    language: Option<&str>,
    prompt: Option<&str>,
) -> Result<Value> {
    use openscreen_core::document::{
        AxcutTranscript, AxcutTranscriptSegment, AxcutWord, TranscriptSegmentKind, WordSource,
    };
    let idx = doc
        .timeline
        .clips
        .iter()
        .position(|clip| clip.id == clip_id)
        .context("Unknown clipId")?;
    let clip = &doc.timeline.clips[idx];
    ensure!(
        clip.inserted_speech.is_none(),
        "Choose recorded footage, not an inserted clip"
    );
    ensure!(
        clip.word_refs.is_empty()
            && !doc
                .timeline
                .erased_narration
                .iter()
                .any(|e| e.clip_id == clip_id)
            && !doc
                .transcripts
                .iter()
                .chain(doc.transcript.iter())
                .any(|t| t.asset_id == clip.asset_id),
        "This clip already has a transcript. Import a fresh occurrence or edit the existing text"
    );
    let asset = doc
        .assets
        .iter()
        .find(|a| a.id == clip.asset_id)
        .context("Missing clip asset")?;
    if crate::take_sounds::echo_cancellation_enabled(doc) {
        let _ = crate::aec_cache::ensure_aec_ready_for_doc(doc, || false);
    }
    let duration = recording_duration(Path::new(&asset.original_path))?;
    let (detected, segments) = recognize_segments(
        config_dir,
        &asset.original_path,
        language,
        prompt,
        Some(duration),
    )?;
    let asset_id = clip.asset_id.clone();
    let mut tr = AxcutTranscript {
        asset_id: asset_id.clone(),
        language: detected
            .or_else(|| language.map(str::to_owned))
            .unwrap_or_else(|| "auto".into()),
        source_dsl_path: None,
        source_json_path: None,
        words: Vec::new(),
        segments: Vec::with_capacity(segments.len()),
    };
    for seg in segments {
        let id = format!("{asset_id}_{}", seg.id);
        let mut word_ids = Vec::with_capacity(seg.words.len());
        for word in seg.words {
            let word_id = format!("{asset_id}_{}", word.id);
            word_ids.push(word_id.clone());
            tr.words.push(AxcutWord {
                fragment_of: None,
                id: word_id,
                segment_id: id.clone(),
                start_sec: word.start_sec,
                end_sec: word.end_sec,
                text: word.text,
                original_text: None,
                source: Some(WordSource::Asr),
                camera_requested: None,
                keep_voice: false,
            });
        }
        tr.segments.push(AxcutTranscriptSegment {
            id,
            kind: TranscriptSegmentKind::Speech,
            start_sec: seg.start_sec,
            end_sec: seg.end_sec,
            text: seg.text,
            word_ids,
        });
    }
    let language = tr.language.clone();
    apply_recognition(doc, tr, Some(clip_id))?;
    let clip = &doc.timeline.clips[idx];
    Ok(json!({"clipId":clip_id,"assetId":clip.asset_id,"language":language,"wordCount":clip.word_refs.len()}))
}

/// Listen to the voices the project knows nothing of yet, for [`openscreen_core::stt::learn`]:
/// where they are in the transcribed recordings, and what the generated ones say.
/// Reading the sound takes time: call it off the interface thread.
pub fn voices(config_dir: &Path, doc: &openscreen_core::document::AxcutDocument) -> openscreen_core::stt::Voices {
    let spoken = |id: &str| doc.transcripts.iter().any(|t| t.asset_id == id && !t.words.is_empty());
    let mut found = std::collections::BTreeMap::new();
    for asset in doc.assets.iter().filter(|a| spoken(&a.id)) {
        let path = asset.effective_audio_source_path();
        if doc.voice_spans.contains_key(path) || found.contains_key(path) {
            continue;
        }
        if let Ok(pcm) = crate::take_sounds::speech_source(Path::new(path)).and_then(|voice| voice_pcm(&voice)) {
            found.insert(path.to_owned(), openscreen_core::stt::speech_in(&pcm));
        }
    }
    let generated: std::collections::BTreeSet<_> = doc
        .audio_tracks
        .iter()
        .filter(|t| t.track_id.as_deref() == Some(openscreen_core::audio_live::GENERATED_NARRATION))
        .filter_map(|t| doc.assets.iter().find(|a| a.id == t.asset_id))
        .filter(|a| !doc.spoken_voices.contains_key(&a.original_path) && Path::new(&a.original_path).is_file())
        .map(|a| PathBuf::from(&a.original_path))
        .collect();
    let generated: Vec<_> = generated.into_iter().collect();
    let language = crate::settings_store::load_persisted_settings(config_dir).tts_audio_config.stt_language;
    let spoken = listen(config_dir, &generated, &language, &AtomicBool::new(false)).unwrap_or_default();
    let words = generated.iter().zip(spoken).filter_map(|(p, s)| Some((p.to_string_lossy().into_owned(), s?))).collect();
    openscreen_core::stt::Voices { spans: found, words }
}

/// A sound as the recognition reads it: one channel, 16 kHz.
fn voice_pcm(sound: &Path) -> Result<Vec<f32>> {
    use crate::settings_store as cfg;
    let mut command = std::process::Command::new(cfg::find_ffmpeg_binary().context("FFmpeg is missing")?);
    cfg::configure_hidden_command(&mut command);
    let out = command
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(sound)
        .args(["-ac", "1", "-ar", "16000", "-f", "s16le", "-"])
        .output()?;
    ensure!(out.status.success(), "No usable audio in this recording");
    Ok(out.stdout.as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.).collect())
}

/// The words of a take from the microphone, timed from its start. The language
/// and the model come from the voice settings. Nothing comes back from a muted microphone.
pub fn hear(config_dir: &Path, take: &Path, vocabulary: &str, stop: &AtomicBool) -> Result<Option<Vec<Heard>>> {
    use crate::settings_store as cfg;
    let pcm = voice_pcm(take)?;
    if !recording::audible(&pcm, 16_000, 1) {
        return Ok(None);
    }
    let voice = cfg::load_persisted_settings(config_dir).tts_audio_config;
    let model = Some(voice.whisper_model.trim()).filter(|m| !m.is_empty());
    let (model, _) = ensure_local_stt_models(config_dir, model, stop)?;
    let server = crate::transcript_ops::spawn_managed_whisper_server(config_dir, model.to_str(), stop)?;
    let transport = openscreen_core::stt::TcpWhisperTransport::new("127.0.0.1", server.port);
    let mut heard = recording::recognize(&transport, &pcm, &voice.stt_language, vocabulary, stop)?;
    recording::follow_sound(&mut heard, &openscreen_core::stt::speech_in(&pcm));
    Ok(Some(heard))
}

/// Where each generated voice says its words. The engine only makes it more precise: without
/// it, or without its model, nothing is downloaded and the sound still tells where the voice is.
pub fn listen(config_dir: &Path, sounds: &[PathBuf], language: &str, stop: &AtomicBool) -> Result<Vec<Option<recording::Spoken>>> {
    if sounds.is_empty() {
        return Ok(Vec::new());
    }
    use crate::settings_store as cfg;
    let model = cfg::load_persisted_settings(config_dir).tts_audio_config.whisper_model;
    let server = discover_local_whisper_model(config_dir, Some(model.trim()).filter(|m| !m.is_empty()))
        .and_then(|model| crate::transcript_ops::spawn_managed_whisper_server(config_dir, model.to_str(), stop).ok());
    let transport = server.as_ref().map(|s| openscreen_core::stt::TcpWhisperTransport::new("127.0.0.1", s.port));
    let mut out = Vec::new();
    for sound in sounds {
        ensure!(!stop.load(Ordering::Relaxed), "Cancelled");
        let pcm = voice_pcm(sound)?;
        let voice = openscreen_core::stt::speech_in(&pcm);
        out.push((!voice.is_empty()).then(|| {
            let heard = transport.as_ref().and_then(|t| recording::recognize(t, &pcm, language, "", stop).ok());
            recording::Spoken { voice, heard: heard.unwrap_or_default() }
        }));
    }
    Ok(out)
}

/// JSON response used by the macOS editor bridge.
pub fn recognize(
    path: &str,
    language: Option<&str>,
    prompt: Option<&str>,
    duration: Option<f64>,
) -> Result<Value> {
    let (detected, segments) = recognize_segments(
        &crate::settings_store::default_app_config_dir(),
        path,
        language,
        prompt,
        duration,
    )?;
    Ok(json!({"assetPath":path,"detectedLanguage":detected,"segments":segments}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whisper_wav_header_describes_only_real_samples() {
        let wav = wav_for_whisper(&vec![0; 6 * 32000]).unwrap();
        assert_eq!(wav.len(), 44 + 6 * 32000);
        assert_eq!(&wav[4..8], &192036u32.to_le_bytes());
        assert_eq!(&wav[40..44], &192000u32.to_le_bytes());
        assert_eq!(
            crate::settings_store::measure_wav_duration_sec(&wav),
            Some(6.)
        );
    }

    #[test]
    fn wav_allows_a_short_tail_merged_into_the_last_chunk() {
        assert!(wav_for_whisper(&vec![0; 103 * 32_000]).is_ok());
        assert!(wav_for_whisper(&[0; 3]).is_err());
    }

    #[test]
    fn dtw_safe_whisper_preference_maps_incompatible_names_and_honors_small_variants() {
        assert_eq!(
            resolve_preferred_whisper_model_hint(None),
            WHISPER_MODEL.file
        );
        assert_eq!(
            resolve_preferred_whisper_model_hint(Some("")),
            WHISPER_MODEL.file
        );
        for incompatible in [
            "Tiny",
            "tiny",
            "ggml-tiny.bin",
            "Base",
            "base",
            "ggml-base.bin",
            "Medium",
            "ggml-medium.bin",
            "Large",
            "ggml-large-v3.bin",
            "ggml-small.en.bin",
            "ggml-silero-v6.2.0.bin",
        ] {
            assert_eq!(
                resolve_preferred_whisper_model_hint(Some(incompatible)),
                WHISPER_MODEL.file,
                "incompatible model '{incompatible}' must map to canonical DTW-safe Small model"
            );
            assert!(
                !is_dtw_safe_whisper_model_name(incompatible),
                "'{incompatible}' must not be classified as DTW-safe"
            );
        }

        assert_eq!(
            resolve_preferred_whisper_model_hint(Some("Small")),
            WHISPER_MODEL.file
        );
        assert_eq!(
            resolve_preferred_whisper_model_hint(Some("ggml-small")),
            WHISPER_MODEL.file
        );
        assert_eq!(
            resolve_preferred_whisper_model_hint(Some("ggml-small-q8_0.bin")),
            "ggml-small-q8_0.bin"
        );
        assert_eq!(
            resolve_preferred_whisper_model_hint(Some("ggml-small.bin")),
            "ggml-small.bin"
        );
        assert_eq!(
            resolve_preferred_whisper_model_hint(Some("ggml-small-q5_1.bin")),
            "ggml-small-q5_1.bin"
        );
        assert!(is_dtw_safe_whisper_model_name("ggml-small-q8_0.bin"));
        assert!(is_dtw_safe_whisper_model_name("ggml-small.bin"));
        assert!(is_dtw_safe_whisper_model_name("/tmp/ggml-small-q5_1.bin"));
    }

    #[test]
    fn model_discovery_searches_both_whisper_ggml_and_stt_models_root_and_rejects_incompatible() {
        let base = std::env::temp_dir().join(format!(
            "openscreen_local_stt_test_{}",
            openscreen_core::store::next_unique_id("stt")
        ));
        let stt_root = base.join("stt-models");
        let ggml_dir = stt_root.join("whisper-ggml");
        std::fs::create_dir_all(&ggml_dir).unwrap();

        // 1. Only incompatible tiny/base models exist -> discovery MUST return None
        // so fresh/legacy installs auto-download the DTW-safe canonical Small model.
        // Use the scoped base dirs so host-installed models in `~/.config/openscreen`
        // cannot affect this isolated unit test on developer machines.
        let scoped_dirs = base_whisper_search_dirs(&base);
        std::fs::write(ggml_dir.join("ggml-tiny.bin"), b"tiny").unwrap();
        std::fs::write(stt_root.join("ggml-base.bin"), b"base").unwrap();
        assert_eq!(discover_local_whisper_model_in_dirs(&scoped_dirs, None), None);
        assert_eq!(
            discover_local_whisper_model_in_dirs(&scoped_dirs, Some("Base")),
            None
        );
        assert_eq!(
            discover_local_whisper_model_in_dirs(&scoped_dirs, Some("ggml-base.bin")),
            None
        );

        // 2. Model placed directly in `<config>/stt-models/` (both Whisper & Silero VAD) is discovered!
        let root_small = stt_root.join("ggml-small-q8_0.bin");
        let root_vad = stt_root.join(SILERO_VAD_MODEL.file);
        std::fs::write(&root_small, b"small-root").unwrap();
        std::fs::write(&root_vad, b"vad-root").unwrap();
        assert_eq!(
            discover_local_whisper_model(&base, Some("Base")),
            Some(root_small.clone())
        );
        assert_eq!(
            crate::settings_store::resolve_installed_vad_model(&base),
            Some(root_vad.clone())
        );

        // 3. Model in `<config>/stt-models/whisper-ggml/` takes priority and user-configured
        // valid Small variant (`ggml-small.bin`) is honored over default when present.
        let nested_small_q8 = ggml_dir.join("ggml-small-q8_0.bin");
        let nested_small_fp16 = ggml_dir.join("ggml-small.bin");
        std::fs::write(&nested_small_q8, b"small-q8").unwrap();
        std::fs::write(&nested_small_fp16, b"small-fp16").unwrap();

        assert_eq!(
            discover_local_whisper_model(&base, None),
            Some(nested_small_q8.clone())
        );
        assert_eq!(
            discover_local_whisper_model(&base, Some("ggml-small.bin")),
            Some(nested_small_fp16.clone())
        );
        // Fast-path ensure_local_stt_models returns existing files without network I/O.
        let cancel = AtomicBool::new(false);
        let (ensured_w, ensured_v) =
            ensure_local_stt_models(&base, Some("ggml-small.bin"), &cancel).unwrap();
        assert_eq!(ensured_w, nested_small_fp16);
        assert_eq!(ensured_v, Some(root_vad));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn model_discovery_checks_linux_xdg_config_and_data_dirs() {
        let base = std::env::temp_dir().join(format!(
            "openscreen_xdg_stt_test_{}",
            openscreen_core::store::next_unique_id("xdg")
        ));
        let home = base.join("home");
        let xdg_cfg = base.join("xdg_config");
        let xdg_data = base.join("xdg_data");
        // Simulate Linux native passing `~/.local/share/openscreen/config` as config_dir.
        let passed_cfg = home
            .join(".local")
            .join("share")
            .join("openscreen")
            .join("config");
        std::fs::create_dir_all(&passed_cfg).unwrap();

        let search_dirs = whisper_search_dirs_with_xdg(
            &passed_cfg,
            Some(xdg_cfg.to_str().unwrap()),
            Some(xdg_data.to_str().unwrap()),
            Some(home.to_str().unwrap()),
        );
        // Verify all 4 canonical Linux XDG roots (both whisper-ggml/ and stt-models/) are searched.
        for root in [
            xdg_cfg.join("openscreen"),
            home.join(".config").join("openscreen"),
            xdg_data.join("openscreen"),
            home.join(".local").join("share").join("openscreen"),
        ] {
            assert!(
                search_dirs.contains(&root.join("stt-models").join(WHISPER_MODEL.cache_dir)),
                "missing whisper-ggml dir for {}",
                root.display()
            );
            assert!(
                search_dirs.contains(&root.join("stt-models")),
                "missing stt-models dir for {}",
                root.display()
            );
        }

        // Case 1: Model only exists in `~/.local/share/openscreen/stt-models/`.
        let home_data_root = home
            .join(".local")
            .join("share")
            .join("openscreen")
            .join("stt-models");
        std::fs::create_dir_all(&home_data_root).unwrap();
        let home_data_model = home_data_root.join(WHISPER_MODEL.file);
        std::fs::write(&home_data_model, b"small-home-data").unwrap();
        assert_eq!(
            discover_local_whisper_model_in_dirs(&search_dirs, None),
            Some(home_data_model)
        );

        // Case 2: Model in `$XDG_DATA_HOME/openscreen/stt-models/whisper-ggml/` overrides `~/.local/share`.
        let xdg_data_ggml = xdg_data
            .join("openscreen")
            .join("stt-models")
            .join(WHISPER_MODEL.cache_dir);
        std::fs::create_dir_all(&xdg_data_ggml).unwrap();
        let xdg_data_model = xdg_data_ggml.join(WHISPER_MODEL.file);
        std::fs::write(&xdg_data_model, b"small-xdg-data").unwrap();
        // Note: `passed_cfg`'s parent IS `~/.local/share/openscreen`, so explicit parent dir
        // takes precedence when `passed_cfg` lives inside `~/.local/share/openscreen`.
        // Verify with an unrelated `passed_cfg` directory.
        let other_cfg = base.join("other_cfg");
        std::fs::create_dir_all(&other_cfg).unwrap();
        let other_dirs = whisper_search_dirs_with_xdg(
            &other_cfg,
            Some(xdg_cfg.to_str().unwrap()),
            Some(xdg_data.to_str().unwrap()),
            Some(home.to_str().unwrap()),
        );
        assert_eq!(
            discover_local_whisper_model_in_dirs(&other_dirs, None),
            Some(xdg_data_model)
        );

        // Case 3: Model in `~/.config/openscreen/stt-models/whisper-ggml/` (real vivobook layout).
        let home_cfg_ggml = home
            .join(".config")
            .join("openscreen")
            .join("stt-models")
            .join(WHISPER_MODEL.cache_dir);
        std::fs::create_dir_all(&home_cfg_ggml).unwrap();
        let home_cfg_model = home_cfg_ggml.join(WHISPER_MODEL.file);
        std::fs::write(&home_cfg_model, b"small-home-cfg").unwrap();
        assert_eq!(
            discover_local_whisper_model_in_dirs(&other_dirs, None),
            Some(home_cfg_model)
        );

        // Case 4: Model in `$XDG_CONFIG_HOME/openscreen/stt-models/whisper-ggml/` has highest XDG priority.
        let xdg_cfg_ggml = xdg_cfg
            .join("openscreen")
            .join("stt-models")
            .join(WHISPER_MODEL.cache_dir);
        std::fs::create_dir_all(&xdg_cfg_ggml).unwrap();
        let xdg_cfg_model = xdg_cfg_ggml.join(WHISPER_MODEL.file);
        std::fs::write(&xdg_cfg_model, b"small-xdg-cfg").unwrap();
        assert_eq!(
            discover_local_whisper_model_in_dirs(&other_dirs, None),
            Some(xdg_cfg_model)
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn opt_in_stt_model_helpers_report_size_and_installed_state() {
        assert_eq!(
            stt_model_download_bytes(),
            WHISPER_MODEL.approximate_bytes + SILERO_VAD_MODEL.approximate_bytes
        );
        assert_eq!(stt_model_download_size_mb(), 265);

        let base = std::env::temp_dir().join(format!(
            "openscreen_optin_stt_helper_test_{}",
            openscreen_core::store::next_unique_id("optin")
        ));
        let ggml_dir = base.join("stt-models").join(WHISPER_MODEL.cache_dir);
        std::fs::create_dir_all(&ggml_dir).unwrap();

        // Incompatible tiny/base files must not count as an installed DTW-safe Whisper model.
        std::fs::write(ggml_dir.join("ggml-base.bin"), b"base").unwrap();
        let scoped_dirs = base_whisper_search_dirs(&base);
        assert!(discover_local_whisper_model_in_dirs(&scoped_dirs, None).is_none());
        #[cfg(not(target_os = "linux"))]
        assert!(!has_any_installed_whisper_model(&base));

        // Once the canonical Small model is present, the helper reports it as installed.
        std::fs::write(ggml_dir.join(WHISPER_MODEL.file), b"small").unwrap();
        assert!(has_any_installed_whisper_model(&base));

        let _ = std::fs::remove_dir_all(&base);
    }
}
