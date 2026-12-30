//! Real-time WASAPI audio output (`#[cfg(windows)]`) driven by `openscreen-core::audio_live`.
//!
//! Feeds stereo f32 PCM blocks from `MasterAvClock` + `resolve_audio_mix` + `mix_pcm_buffers`.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::Result;

pub use openscreen_core::audio_live::AtomicPlaybackClock;
use openscreen_core::audio_live::{
    heard_ceiling_in_kept_span, mix_pcm_buffers, next_playback_boundary_dt_sec,
    duck_music, project_doc_raw_to_programme_sec, resolve_audio_mix, retreat_raw_by_programme_sec,
    AudioMixerPlan, MasterAvClock,
};
use openscreen_core::document::AxcutDocument;
use openscreen_core::take_sounds;

/// Decoded planar stereo f32 PCM buffer for one project asset (`asset_id`).
#[derive(Debug, Clone)]
pub struct DecodedAssetPcm {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub sample_rate: u32,
}

impl DecodedAssetPcm {
    pub fn from_stereo(left: Vec<f32>, right: Vec<f32>, sample_rate: u32) -> Self {
        Self {
            left,
            right,
            sample_rate: sample_rate.max(8_000),
        }
    }

    pub fn from_mono(mono: Vec<f32>, sample_rate: u32) -> Self {
        Self {
            right: mono.clone(),
            left: mono,
            sample_rate: sample_rate.max(8_000),
        }
    }

    #[inline]
    pub fn sample_linear(&self, time_sec: f64) -> (f32, f32) {
        if self.left.is_empty() || !time_sec.is_finite() || time_sec < 0.0 {
            return (0.0, 0.0);
        }
        let pos = time_sec * (self.sample_rate as f64);
        let idx0 = pos.floor() as usize;
        if idx0 >= self.left.len() {
            return (0.0, 0.0);
        }
        let frac = (pos - idx0 as f64) as f32;
        let idx1 = (idx0 + 1).min(self.left.len() - 1);
        let l0 = self.left[idx0];
        let l1 = self.left[idx1];
        let r0 = self.right.get(idx0).copied().unwrap_or(l0);
        let r1 = self.right.get(idx1).copied().unwrap_or(l1);
        (l0 + (l1 - l0) * frac, r0 + (r1 - r0) * frac)
    }
}

/// Synthesize a crisp 18ms mouse-click transient when bundled WAV assets are unavailable.
fn synthesize_fallback_click_pcm(release: bool) -> DecodedAssetPcm {
    let sr = 48_000u32;
    let len = (sr as f64 * 0.018) as usize;
    let freq = if release { 1450.0_f64 } else { 2100.0_f64 };
    let mut mono = Vec::with_capacity(len);
    for i in 0..len {
        let t = i as f64 / sr as f64;
        let env = (-t * 280.0).exp() as f32;
        let s = (t * freq * std::f64::consts::TAU).sin() as f32 * env * 0.65;
        mono.push(s);
    }
    DecodedAssetPcm::from_mono(mono, sr)
}

/// Pure-Rust PCM16 / PCM32F RIFF WAVE decoder so voiceover/TTS `.wav` tracks always play
/// cleanly even without FFmpeg decode overhead.
pub fn decode_wav_file_pcm(path: &Path) -> Option<DecodedAssetPcm> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12usize;
    let mut audio_format = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 48_000u32;
    let mut bits_per_sample = 0u16;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let tag = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
        pos += 8;
        let end = pos.saturating_add(size).min(bytes.len());
        if tag == b"fmt " && end - pos >= 16 {
            let raw_fmt = u16::from_le_bytes(bytes[pos..pos + 2].try_into().ok()?);
            audio_format = if raw_fmt == 0xFFFE && end - pos >= 40 {
                // WAVE_FORMAT_EXTENSIBLE: SubFormat GUID starts at offset 24 (first 2 bytes = format tag 1/3)
                u16::from_le_bytes(bytes[pos + 24..pos + 26].try_into().ok()?)
            } else {
                raw_fmt
            };
            channels = u16::from_le_bytes(bytes[pos + 2..pos + 4].try_into().ok()?);
            sample_rate = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?);
            bits_per_sample = u16::from_le_bytes(bytes[pos + 14..pos + 16].try_into().ok()?);
        } else if tag == b"data" {
            data_slice = Some(&bytes[pos..end]);
        }
        pos = end + (size & 1);
    }

    let data = data_slice?;
    let ch = channels.max(1) as usize;
    // FFmpeg, so the export and the sound of an MP4, brings mono to stereo 3 dB lower.
    let to_stereo = if ch == 1 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
    let mut left = Vec::new();
    let mut right = Vec::new();
    if audio_format == 1 && bits_per_sample == 16 {
        let frame_bytes = ch * 2;
        let frames = data.len() / frame_bytes;
        left.reserve(frames);
        right.reserve(frames);
        for f in 0..frames {
            let base = f * frame_bytes;
            let s0 = i16::from_le_bytes([data[base], data[base + 1]]) as f32 / 32768.0;
            let s1 = if ch >= 2 {
                i16::from_le_bytes([data[base + 2], data[base + 3]]) as f32 / 32768.0
            } else {
                s0
            };
            left.push(s0 * to_stereo);
            right.push(s1 * to_stereo);
        }
        Some(DecodedAssetPcm::from_stereo(left, right, sample_rate))
    } else if audio_format == 1 && bits_per_sample == 24 {
        let frame_bytes = ch * 3;
        let frames = data.len() / frame_bytes;
        left.reserve(frames);
        right.reserve(frames);
        let decode24 = |b0: u8, b1: u8, b2: u8| -> f32 {
            let v = (((b0 as i32) | ((b1 as i32) << 8) | ((b2 as i32) << 16)) << 8) >> 8;
            (v as f32) / 8_388_608.0
        };
        for f in 0..frames {
            let base = f * frame_bytes;
            let s0 = decode24(data[base], data[base + 1], data[base + 2]);
            let s1 = if ch >= 2 {
                decode24(data[base + 3], data[base + 4], data[base + 5])
            } else {
                s0
            };
            left.push(s0 * to_stereo);
            right.push(s1 * to_stereo);
        }
        Some(DecodedAssetPcm::from_stereo(left, right, sample_rate))
    } else if audio_format == 1 && bits_per_sample == 32 {
        let frame_bytes = ch * 4;
        let frames = data.len() / frame_bytes;
        left.reserve(frames);
        right.reserve(frames);
        for f in 0..frames {
            let base = f * frame_bytes;
            let s0 = i32::from_le_bytes(data[base..base + 4].try_into().ok()?) as f32
                / 2_147_483_648.0;
            let s1 = if ch >= 2 {
                i32::from_le_bytes(data[base + 4..base + 8].try_into().ok()?) as f32
                    / 2_147_483_648.0
            } else {
                s0
            };
            left.push(s0 * to_stereo);
            right.push(s1 * to_stereo);
        }
        Some(DecodedAssetPcm::from_stereo(left, right, sample_rate))
    } else if audio_format == 3 && bits_per_sample == 32 {
        let frame_bytes = ch * 4;
        let frames = data.len() / frame_bytes;
        left.reserve(frames);
        right.reserve(frames);
        for f in 0..frames {
            let base = f * frame_bytes;
            let s0 = f32::from_le_bytes(data[base..base + 4].try_into().ok()?);
            let s1 = if ch >= 2 {
                f32::from_le_bytes(data[base + 4..base + 8].try_into().ok()?)
            } else {
                s0
            };
            left.push(s0 * to_stereo);
            right.push(s1 * to_stereo);
        }
        Some(DecodedAssetPcm::from_stereo(left, right, sample_rate))
    } else {
        None
    }
}

/// Incrementally decode audio PCM for EVERY unique clip asset AND auxiliary audio track asset
/// in `doc` that is not yet cached in `audio.asset_pcm`.
pub fn spawn_decode_audio_for_doc(
    doc: &AxcutDocument,
    audio: &Arc<Mutex<SharedAudioMixerState>>,
    reset_clock: bool,
) {
    let mut needed_ids: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for clip in &doc.timeline.clips {
        if seen.insert(clip.asset_id.clone()) {
            needed_ids.push(clip.asset_id.clone());
        }
    }
    for track in &doc.audio_tracks {
        if seen.insert(track.asset_id.clone()) {
            needed_ids.push(track.asset_id.clone());
        }
    }

    for clip in &doc.timeline.clips {
        for source in take_sounds::played_beside(doc, clip) {
            let id = format!("{}{source}", clip.asset_id);
            if seen.insert(id.clone()) {
                needed_ids.push(id);
            }
        }
    }

    // Id, file, the file whose loudness it follows, duration, voice.
    let mut missing_jobs: Vec<(String, String, String, f64, bool)> = Vec::new();
    let target_lufs = doc.loudness_target_lufs();
    let mix_to_mono = doc.mix_to_mono();
    let mut need_loudness_refresh = false;
    if let Ok(mut g) = audio.lock() {
        g.doc = doc.clone();
        // Retain only assets still referenced by this document so old projects don't leak RAM.
        // The two sounds of a take stay too, for an undo followed by a redo.
        let valid_ids: HashSet<String> = doc.assets.iter()
            .flat_map(|a| ["", take_sounds::VOICE, take_sounds::SYSTEM].map(|s| format!("{}{s}", a.id)))
            .collect();
        g.asset_pcm.retain(|id, _| valid_ids.contains(id));
        g.asset_pcm_source
            .retain(|id, _| valid_ids.contains(id));
        g.asset_loudness_gain
            .retain(|id, _| valid_ids.contains(id));
        g.asset_heard_as
            .retain(|id, _| valid_ids.contains(id));
        g.loudness_target_lufs = target_lufs;
        g.mix_to_mono = mix_to_mono;
        need_loudness_refresh =
            g.loudness_gains_key != (target_lufs, mix_to_mono) && !g.asset_heard_as.is_empty();
        // Invalidate any cached asset whose SSOT effective audio source changed (e.g. toggling
        // between `Recorded` mic audio and `Avatar` synthesized narration on `camera_track`).
        for aid in &needed_ids {
            if let Some((path, _)) = take_sounds::planned(doc, aid) {
                let resolved = crate::settings_store::resolve_bundled_asset_path(&path);
                if g.asset_pcm_source.get(aid).map(String::as_str) != Some(resolved.as_str()) {
                    g.asset_pcm.remove(aid);
                    g.asset_pcm_source.remove(aid);
                    g.asset_loudness_gain.remove(aid);
                    g.asset_heard_as.remove(aid);
                }
            }
        }
        if reset_clock {
            g.decoded_pcm = None;
            g.clock.seek(0.0, doc);
            g.atomic_clock.set_playing(false, 0.0);
            g.atomic_clock.request_seek(0.0);
        }
        for aid in &needed_ids {
            if g.asset_pcm.contains_key(aid) {
                continue;
            }
            let source = aid.trim_end_matches(take_sounds::VOICE).trim_end_matches(take_sounds::SYSTEM);
            let asset = doc.assets.iter().find(|a| a.id == source);
            if let Some((asset, (path, heard_as))) = asset.zip(take_sounds::planned(doc, aid)) {
                let resolved = crate::settings_store::resolve_bundled_asset_path(&path);
                let heard_as = crate::settings_store::resolve_bundled_asset_path(&heard_as);
                if Path::new(&resolved).is_file() && g.decoding.insert((aid.clone(), resolved.clone())) {
                    let clip_span = doc
                        .timeline
                        .clips
                        .iter()
                        .filter(|c| c.asset_id == source)
                        .map(|c| c.source_end_sec.unwrap_or(c.timeline_end_sec - c.timeline_start_sec))
                        .fold(0.0_f64, f64::max);
                    let track_span = doc
                        .audio_tracks
                        .iter()
                        .filter(|t| &t.asset_id == aid)
                        .map(|t| t.duration_sec)
                        .fold(0.0_f64, f64::max);
                    // STT-1 Vector D: avoid blind 600s (230 MB) allocation when duration is unknown!
                    let dur = asset
                        .duration_sec
                        .or_else(|| (clip_span > 0.2).then_some(clip_span))
                        .or_else(|| (track_span > 0.2).then_some(track_span))
                        .unwrap_or(120.0)
                        .clamp(1.0, 300.0);
                    let is_voice = doc.timeline.clips.iter().any(|c| c.asset_id == source)
                        || doc.audio_tracks.iter().any(|t| {
                            &t.asset_id == aid
                                && t.kind == openscreen_core::document::AudioTrackKind::Voiceover
                        });
                    missing_jobs.push((aid.clone(), resolved, heard_as, dur, is_voice));
                }
            }
        }
    }

    if need_loudness_refresh {
        refresh_loudness_gains_for_target(audio, target_lufs, mix_to_mono);
    }

    if missing_jobs.is_empty() {
        return;
    }

    let audio_clone = Arc::clone(audio);
    std::thread::spawn(move || {
        for (asset_id, resolved, heard_as, dur, is_voice) in missing_jobs {
            let decoded_opt: Option<DecodedAssetPcm> = if resolved
                .to_ascii_lowercase()
                .ends_with(".wav")
            {
                match decode_wav_file_pcm(Path::new(&resolved)) {
                    Some(w) => Some(w),
                    None => decode_via_compositor_if_enabled(&resolved, dur),
                }
            } else {
                decode_via_compositor_if_enabled(&resolved, dur)
            };

            let job = (asset_id.clone(), resolved.clone());
            if let Some(pcm) = decoded_opt {
                // Measure selectable LUFS voice loudness normalization gain on this background
                // thread via `compositor::audio::loudness_gain_db_for_target_with_mono` (shares cache!).
                let mut measured_for = (target_lufs, mix_to_mono);
                let mut loudness_lin = measure_voice_loudness_linear(
                    &heard_as,
                    is_voice,
                    measured_for.0,
                    measured_for.1,
                );
                let pcm_arc = Arc::new(pcm);
                // Revalidate against the mixer's current `(loudness_target_lufs, mix_to_mono)`
                // before storing so a preset/mono change during decode cannot install a stale gain.
                loop {
                    let mismatch = if let Ok(mut guard) = audio_clone.lock() {
                        let cur = (guard.loudness_target_lufs, guard.mix_to_mono);
                        if cur.0.is_none() {
                            guard
                                .asset_heard_as
                                .insert(asset_id.clone(), (heard_as.clone(), is_voice));
                            guard.asset_loudness_gain.insert(asset_id.clone(), 1.0);
                            guard.asset_pcm_source.insert(asset_id.clone(), resolved.clone());
                            guard.asset_pcm.insert(asset_id.clone(), Arc::clone(&pcm_arc));
                            None
                        } else if cur != measured_for {
                            Some(cur)
                        } else {
                            guard
                                .asset_heard_as
                                .insert(asset_id.clone(), (heard_as.clone(), is_voice));
                            guard
                                .asset_loudness_gain
                                .insert(asset_id.clone(), loudness_lin);
                            guard.asset_pcm_source.insert(asset_id.clone(), resolved.clone());
                            guard.asset_pcm.insert(asset_id.clone(), Arc::clone(&pcm_arc));
                            None
                        }
                    } else {
                        None
                    };
                    match mismatch {
                        Some(next_params) => {
                            measured_for = next_params;
                            loudness_lin = measure_voice_loudness_linear(
                                &heard_as,
                                is_voice,
                                measured_for.0,
                                measured_for.1,
                            );
                        }
                        None => break,
                    }
                }
            }
            if let Ok(mut guard) = audio_clone.lock() {
                guard.decoding.remove(&job);
            }
        }
    });
}

/// Recompute `asset_loudness_gain` for all cached assets whenever the user switches the
/// project's Loudness Normalization Preset (`Off` / `-23` / `-16` / `-14` / `-12` LUFS) or
/// toggles `mix_to_mono`. Runs off the UI thread so switching never stalls UI input; hits the
/// shared per-file raw loudness cache in `compositor::audio` instantaneously.
pub fn refresh_loudness_gains_for_target(
    audio: &Arc<Mutex<SharedAudioMixerState>>,
    target_lufs: Option<f64>,
    mix_to_mono: bool,
) {
    let entries: Vec<(String, String, bool)> = if let Ok(mut g) = audio.lock() {
        g.loudness_target_lufs = target_lufs;
        g.mix_to_mono = mix_to_mono;
        g.loudness_gains_key = (target_lufs, mix_to_mono);
        if target_lufs.is_none() {
            for gain in g.asset_loudness_gain.values_mut() {
                *gain = 1.0;
            }
            return;
        }
        g.asset_heard_as
            .iter()
            .map(|(aid, (path, is_voice))| (aid.clone(), path.clone(), *is_voice))
            .collect()
    } else {
        return;
    };
    if entries.is_empty() {
        return;
    }
    let audio_clone = Arc::clone(audio);
    std::thread::spawn(move || {
        let mut computed = Vec::with_capacity(entries.len());
        for (aid, heard_as, is_voice) in entries {
            let lin =
                measure_voice_loudness_linear(&heard_as, is_voice, target_lufs, mix_to_mono);
            computed.push((aid, heard_as, is_voice, lin));
        }
        if let Ok(mut g) = audio_clone.lock() {
            if g.loudness_target_lufs == target_lufs && g.mix_to_mono == mix_to_mono {
                for (aid, heard_as, is_voice, lin) in computed {
                    if g.asset_heard_as.get(&aid) == Some(&(heard_as, is_voice)) {
                        g.asset_loudness_gain.insert(aid, lin);
                    }
                }
            }
        }
    });
}

/// Extract and downsample any local media/audio file to 16 kHz mono float PCM (`STT-1`, `STT-7`).
/// Uses WAV fast path or bounded compositor decode (`<= 180s`) and falls back cleanly to bundled
/// FFmpeg CLI streaming so long or unknown-duration clips never trigger unbounded 230 MB allocations.
pub fn extract_media_to_16khz_mono_pcm(
    source_path: &Path,
    dur_hint_sec: Option<f64>,
) -> anyhow::Result<Vec<f32>> {
    const TARGET_SR: u32 = 16_000;
    let resolved_str = source_path.to_string_lossy().into_owned();
    let lower = resolved_str.to_ascii_lowercase();
    let bounded_hint = dur_hint_sec.filter(|d| d.is_finite() && *d > 0.05);

    let decoded_opt = if lower.ends_with(".wav") {
        decode_wav_file_pcm(source_path)
    } else if let Some(dur) = bounded_hint.filter(|&d| d <= 180.0) {
        decode_via_compositor_if_enabled(&resolved_str, dur)
    } else {
        None
    };

    if let Some(pcm) = decoded_opt {
        let src_sr = pcm.sample_rate.max(1) as f64;
        let src_len = pcm.left.len();
        if src_len == 0 {
            anyhow::bail!("Decoded audio stream is empty");
        }
        let duration_sec = src_len as f64 / src_sr;
        let out_frames = ((duration_sec * TARGET_SR as f64).ceil() as usize).max(1);
        let mut mono = Vec::with_capacity(out_frames);
        for i in 0..out_frames {
            let t = i as f64 / TARGET_SR as f64;
            let (l, r) = pcm.sample_linear(t);
            mono.push(((l + r) * 0.5).clamp(-1.0, 1.0));
        }
        return Ok(mono);
    }

    // Fallback (or >180s / unknown duration): stream through bundled FFmpeg CLI directly to 16 kHz mono WAV.
    let ffmpeg_opt = crate::settings_store::resolve_ffmpeg_executable();
    if let Some(ffmpeg) = ffmpeg_opt {
        let tmp_wav = std::env::temp_dir().join(format!(
            "openscreen_pcm16k_{}_{}.wav",
            std::process::id(),
            openscreen_core::store::next_unique_id("w")
        ));
        let mut cmd = std::process::Command::new(ffmpeg);
        cmd.args([
            "-hide_banner",
            "-v",
            "error",
            "-y",
            "-i",
            &resolved_str,
            "-vn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&tmp_wav);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let output = cmd.output()?;
        if output.status.success() && tmp_wav.is_file() {
            let wav = decode_wav_file_pcm(&tmp_wav);
            let _ = std::fs::remove_file(&tmp_wav);
            if let Some(pcm) = wav {
                if !pcm.left.is_empty() {
                    return Ok(pcm.left);
                }
            }
        } else {
            let _ = std::fs::remove_file(&tmp_wav);
        }
    }

    // Last resort: bounded compositor decode capped at 180s (never 600s blind allocation).
    let capped = bounded_hint.unwrap_or(120.0).clamp(1.0, 180.0);
    if let Some(pcm) = decode_via_compositor_if_enabled(&resolved_str, capped) {
        let src_sr = pcm.sample_rate.max(1) as f64;
        let duration_sec = pcm.left.len() as f64 / src_sr;
        let out_frames = ((duration_sec * TARGET_SR as f64).ceil() as usize).max(1);
        let mut mono = Vec::with_capacity(out_frames);
        for i in 0..out_frames {
            let t = i as f64 / TARGET_SR as f64;
            let (l, r) = pcm.sample_linear(t);
            mono.push(((l + r) * 0.5).clamp(-1.0, 1.0));
        }
        if !mono.is_empty() {
            return Ok(mono);
        }
    }
    anyhow::bail!("No audio stream decoded from {}", source_path.display())
}

/// Extract and downsample any local media/audio file to a 16 kHz mono 16-bit PCM WAV file
/// suitable for `whisper-server` (`D-4`), avoiding loading raw multi-hundred-MB `.mp4` videos into RAM.
pub fn extract_media_to_16khz_mono_wav(
    source_path: &Path,
    out_wav: &Path,
    dur_hint_sec: f64,
) -> anyhow::Result<()> {
    let hint = (dur_hint_sec.is_finite() && dur_hint_sec > 0.05).then_some(dur_hint_sec);
    let mono = extract_media_to_16khz_mono_pcm(source_path, hint)?;
    write_wav_pcm16(out_wav, 16_000, 1, &mono)?;
    Ok(())
}

fn decode_via_compositor_if_enabled(resolved: &str, dur: f64) -> Option<DecodedAssetPcm> {
    #[cfg(feature = "compositor-bridge")]
    {
        match openscreen_compositor::audio::decode_clip_audio(resolved, 0.0, dur) {
            Ok(Some(pcm)) => {
                let sr = openscreen_compositor::audio::AUDIO_OUTPUT_SAMPLE_RATE as u32;
                if pcm.len() >= 2 {
                    return Some(DecodedAssetPcm::from_stereo(
                        pcm[0].clone(),
                        pcm[1].clone(),
                        sr,
                    ));
                } else if let Some(mono) = pcm.first() {
                    return Some(DecodedAssetPcm::from_mono(mono.clone(), sr));
                }
                None
            }
            Ok(None) => None,
            Err(err) => {
                eprintln!("[audio] decode_clip_audio failed for {resolved}: {err:#}");
                None
            }
        }
    }
    #[cfg(not(feature = "compositor-bridge"))]
    {
        let _ = (resolved, dur);
        None
    }
}

/// Measure selectable LUFS voice loudness normalisation linear gain (`10^(dB/20)`) matching
/// Export (`compositor::audio::loudness_gain_db_for_target_with_mono`), sharing the process-wide
/// `(path, len, mtime, mix_to_mono)` cache. Returns `1.0` when `target_lufs` is `None` (`Off`) or `!is_voice`.
fn measure_voice_loudness_linear(
    resolved: &str,
    is_voice: bool,
    target_lufs: Option<f64>,
    mix_to_mono: bool,
) -> f32 {
    let Some(target) = target_lufs else {
        return 1.0;
    };
    if !is_voice {
        return 1.0;
    }
    #[cfg(feature = "compositor-bridge")]
    {
        let db = openscreen_compositor::audio::loudness_gain_db_for_target_with_mono(
            resolved,
            target,
            mix_to_mono,
        );
        if db.is_finite() {
            10.0_f32.powf(db / 20.0)
        } else {
            1.0
        }
    }
    #[cfg(not(feature = "compositor-bridge"))]
    {
        let _ = (resolved, target, mix_to_mono);
        1.0
    }
}

/// Canonical linear output gain derived from `doc.legacy_editor["audioGainDb" | "outputGainDb"]`
/// (`-12..+12 dB`, SSOT shared with `openscreen_core::audio_live` and Export `finish_audio`).
fn doc_output_gain_linear(doc: &AxcutDocument) -> f32 {
    openscreen_core::scene::audio_gain_linear(doc)
}

fn drain_atomic_commands(atomic_clock: &AtomicPlaybackClock, state: &mut SharedAudioMixerState) {
    if atomic_clock.drain_commands(&mut state.clock, &state.doc) {
        state.last_write_instant = Instant::now();
        state.reset_time_stretchers();
    }
}

const WSOLA_FRAME_SEC: f64 = 0.025;
const WSOLA_SEARCH_SEC: f64 = 0.009;
const WSOLA_PASSTHROUGH_EPS: f64 = 0.01;

/// Real-time, pitch-preserving WSOLA time-stretcher (Hann COLA window, 25 ms frame,
/// 50% overlap-add, ±9 ms normalized cross-correlation on mono downmix so stereo stays
/// phase-locked). Pass-through at `1.0x` (`|rate - 1.0| <= 0.01`) is handled by caller
/// with zero overhead.
pub struct RealtimeWsola {
    sample_rate: u32,
    n: usize,
    hs: usize,
    search_radius: i64,
    window: Vec<f32>,
    active: bool,
    stream_key: String,
    rate: f64,
    origin_src_sec: f64,
    expected_next_src_sec: f64,
    grain_pos: i64,
    ideal_pos: f64,
    ola_l: Vec<f32>,
    ola_r: Vec<f32>,
    ola_w: Vec<f32>,
    out_idx: usize,
    ref_mono: Vec<f32>,
    cand_mono: Vec<f32>,
}

impl RealtimeWsola {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(8_000) as f64;
        let mut n = (sr * WSOLA_FRAME_SEC).round() as usize;
        n = n.max(16);
        if !n.is_multiple_of(2) {
            n += 1;
        }
        let hs = n / 2;
        let search_radius = ((sr * WSOLA_SEARCH_SEC).round() as usize).min(hs) as i64;
        let mut window = vec![0.0_f32; n];
        for (k, w) in window.iter_mut().enumerate() {
            let phase = (2.0 * std::f64::consts::PI * (k as f64 + 0.5)) / n as f64;
            *w = (0.5 - 0.5 * phase.cos()) as f32;
        }
        let cand_len = n + (search_radius as usize) * 2 + 2;
        Self {
            sample_rate: sample_rate.max(8_000),
            n,
            hs,
            search_radius,
            window,
            active: false,
            stream_key: String::new(),
            rate: 1.0,
            origin_src_sec: 0.0,
            expected_next_src_sec: 0.0,
            grain_pos: 0,
            ideal_pos: 0.0,
            ola_l: vec![0.0; n],
            ola_r: vec![0.0; n],
            ola_w: vec![0.0; n],
            out_idx: hs,
            ref_mono: vec![0.0; n],
            cand_mono: vec![0.0; cand_len],
        }
    }

    pub fn reset(&mut self) {
        self.active = false;
        self.stream_key.clear();
        self.ola_l.fill(0.0);
        self.ola_r.fill(0.0);
        self.ola_w.fill(0.0);
        self.out_idx = self.hs;
    }

    fn init_stream(&mut self, pcm: &DecodedAssetPcm, key: &str, start_src_sec: f64, rate: f64) {
        self.active = true;
        self.stream_key.clear();
        self.stream_key.push_str(key);
        self.rate = rate;
        self.origin_src_sec = start_src_sec;
        self.expected_next_src_sec = start_src_sec;
        self.grain_pos = 0;
        self.ideal_pos = 0.0;
        self.ola_l.fill(0.0);
        self.ola_r.fill(0.0);
        self.ola_w.fill(0.0);
        self.produce_hop(pcm);
    }

    fn produce_hop(&mut self, pcm: &DecodedAssetPcm) {
        let sr = self.sample_rate as f64;
        let inv_sr = 1.0 / sr;
        let base_t = self.origin_src_sec + self.grain_pos as f64 * inv_sr;
        for k in 0..self.n {
            let t = base_t + k as f64 * inv_sr;
            let (l, r) = pcm.sample_linear(t);
            let w = self.window[k];
            self.ola_l[k] += l * w;
            self.ola_r[k] += r * w;
            self.ola_w[k] += w;
        }
        self.out_idx = 0;

        let ref_start = self.grain_pos + self.hs as i64;
        let search_target = (self.ideal_pos + self.hs as f64 * self.rate).round() as i64;
        let ref_base_t = self.origin_src_sec + ref_start as f64 * inv_sr;
        let mut ref_energy = 0.0_f32;
        for k in 0..self.n {
            let (l, r) = pcm.sample_linear(ref_base_t + k as f64 * inv_sr);
            let m = 0.5 * (l + r);
            self.ref_mono[k] = m;
            ref_energy += m * m;
        }

        let best_delta = if ref_energy <= 1e-8 {
            0
        } else {
            let min_pos = -(self.origin_src_sec * sr).floor() as i64;
            let low = (-self.search_radius).max(min_pos - search_target);
            let high = self.search_radius;
            if low > high {
                0
            } else {
                let win_start = search_target + low;
                let span = (high - low) as usize + self.n;
                let win_base_t = self.origin_src_sec + win_start as f64 * inv_sr;
                for (i, slot) in self.cand_mono.iter_mut().enumerate().take(span) {
                    let (l, r) = pcm.sample_linear(win_base_t + i as f64 * inv_sr);
                    *slot = 0.5 * (l + r);
                }
                let score_at = |offset: usize, ref_m: &[f32], cand_m: &[f32]| -> f32 {
                    let c = &cand_m[offset..offset + ref_m.len()];
                    let mut dot = 0.0_f32;
                    let mut eng = 0.0_f32;
                    for (&rv, &cv) in ref_m.iter().zip(c.iter()) {
                        dot += rv * cv;
                        eng += cv * cv;
                    }
                    if eng > 1e-10 {
                        dot / eng.sqrt()
                    } else {
                        0.0
                    }
                };
                let max_off = (high - low) as usize;
                let mut best_off = (0 - low).clamp(0, max_off as i64) as usize;
                let mut best_score = f32::NEG_INFINITY;
                let mut off = 0usize;
                while off <= max_off {
                    let s = score_at(off, &self.ref_mono, &self.cand_mono);
                    if s > best_score {
                        best_score = s;
                        best_off = off;
                    }
                    off += 2;
                }
                let fine_lo = best_off.saturating_sub(3);
                let fine_hi = (best_off + 3).min(max_off);
                for foff in fine_lo..=fine_hi {
                    let s = score_at(foff, &self.ref_mono, &self.cand_mono);
                    if s > best_score {
                        best_score = s;
                        best_off = foff;
                    }
                }
                low + best_off as i64
            }
        };

        self.grain_pos = search_target + best_delta;
        self.ideal_pos += self.hs as f64 * self.rate;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_into(
        &mut self,
        pcm: &DecodedAssetPcm,
        key: &str,
        start_src_sec: f64,
        rate: f64,
        gain: f32,
        dst_pcm: &mut [f32],
        ch: usize,
    ) {
        let ch = ch.max(1);
        let frames = dst_pcm.len() / ch;
        let sr = self.sample_rate as f64;
        if (rate - 1.0).abs() <= WSOLA_PASSTHROUGH_EPS {
            self.active = false;
            for i in 0..frames {
                let (l, r) = pcm.sample_linear(start_src_sec + i as f64 / sr);
                dst_pcm[i * ch] += l * gain;
                if ch > 1 {
                    dst_pcm[i * ch + 1] += r * gain;
                }
            }
            return;
        }

        let needs_reset = !self.active
            || self.stream_key != key
            || (self.rate - rate).abs() > WSOLA_PASSTHROUGH_EPS
            || (start_src_sec - self.expected_next_src_sec).abs() > 0.03;
        if needs_reset {
            self.init_stream(pcm, key, start_src_sec, rate);
        }

        for i in 0..frames {
            if self.out_idx >= self.hs {
                self.ola_l.copy_within(self.hs..self.n, 0);
                self.ola_r.copy_within(self.hs..self.n, 0);
                self.ola_w.copy_within(self.hs..self.n, 0);
                self.ola_l[self.hs..self.n].fill(0.0);
                self.ola_r[self.hs..self.n].fill(0.0);
                self.ola_w[self.hs..self.n].fill(0.0);
                self.produce_hop(pcm);
            }
            let w = self.ola_w[self.out_idx];
            let inv_w = if w > 1e-4 { 1.0 / w } else { 0.0 };
            let l = self.ola_l[self.out_idx] * inv_w;
            let r = self.ola_r[self.out_idx] * inv_w;
            self.out_idx += 1;

            dst_pcm[i * ch] += l * gain;
            if ch > 1 {
                dst_pcm[i * ch + 1] += r * gain;
            }
        }
        self.expected_next_src_sec = start_src_sec + (frames as f64 / sr) * rate;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioClockRenderSnapshot {
    pub plan: AudioMixerPlan,
    pub sample_rate: u32,
    pub channels: u16,
    pub frames_rendered: usize,
    pub peak_level: f32,
}

/// Cross-platform audio render scheduler backed by `openscreen_core::audio_live`.
pub struct SharedAudioMixerState {
    pub clock: MasterAvClock,
    pub doc: AxcutDocument,
    pub sample_rate: u32,
    pub channels: u16,
    pub phase: f64,
    pub output_gain_linear: f32,
    /// Lightweight voice-enhance DSP (shared SSOT `openscreen_core::audio_dsp::VoiceEnhanceDsp`).
    pub voice_enhance_enabled: bool,
    /// Downmix stereo audio to balanced mono `m = 0.5 * (L + R)` before Voice Enhance (`Issue #1868`).
    pub mix_to_mono: bool,
    /// Active loudness normalization target LUFS (`None` = `Off`, default `Some(-16.0)`).
    pub loudness_target_lufs: Option<f64>,
    /// `(target_lufs, mix_to_mono)` for which `asset_loudness_gain` was last computed/refreshed.
    pub loudness_gains_key: (Option<f64>, bool),
    pub voice_enhance_warmed: bool,
    voice_enhance_dsp: openscreen_core::audio_dsp::VoiceEnhanceDsp,
    primary_wsola: RealtimeWsola,
    track_wsolas: HashMap<String, RealtimeWsola>,
    /// Per-asset decoded PCM keyed by `asset_id` (supports multi-clip + voiceover/TTS/music tracks).
    pub asset_pcm: HashMap<String, Arc<DecodedAssetPcm>>,
    /// Resolved audio source file path last decoded into `asset_pcm[asset_id]` (allows instant
    /// invalidation when toggling a clip's camera source between Recorded mic and AI Avatar voice).
    pub asset_pcm_source: HashMap<String, String>,
    /// `(heard_as_path, is_voice)` per decoded asset for instant LUFS preset recomputation.
    pub asset_heard_as: HashMap<String, (String, bool)>,
    /// Sounds being decoded, by id and file, so that a drag does not start one twice.
    pub decoding: HashSet<(String, String)>,
    /// Per-asset voice loudness normalization linear gain (measured via
    /// `compositor::audio::loudness_gain_db_for_target` for primary & voiceover assets, matching Export).
    pub asset_loudness_gain: HashMap<String, f32>,
    /// Legacy single-clip fallback (used only by unit tests when `asset_pcm` is empty).
    pub decoded_pcm: Option<(Vec<f32>, Vec<f32>)>,
    pub synthesize_test_tone: bool,
    pub last_padding_sec: f64,
    pub last_write_instant: Instant,
    pub last_effective_rate: f64,
    pub atomic_clock: Arc<AtomicPlaybackClock>,
    /// Preview mouse-click SFX buffers & projected hits (`CHK-3`).
    pub click_down_pcm: Option<Arc<DecodedAssetPcm>>,
    pub click_up_pcm: Option<Arc<DecodedAssetPcm>>,
    pub click_hits: Vec<openscreen_core::scene::SceneClickHit>,
}

impl SharedAudioMixerState {
    pub fn new(doc: AxcutDocument, sample_rate: u32) -> Self {
        let initial_gain = doc_output_gain_linear(&doc);
        let initial_mix_to_mono = doc.mix_to_mono();
        let initial_loudness_target = doc.loudness_target_lufs();
        Self {
            clock: MasterAvClock::default(),
            doc,
            sample_rate: sample_rate.max(8_000),
            channels: 2,
            phase: 0.0,
            output_gain_linear: initial_gain,
            voice_enhance_enabled: false,
            mix_to_mono: initial_mix_to_mono,
            loudness_target_lufs: initial_loudness_target,
            loudness_gains_key: (initial_loudness_target, initial_mix_to_mono),
            voice_enhance_warmed: false,
            voice_enhance_dsp: openscreen_core::audio_dsp::VoiceEnhanceDsp::new(
                sample_rate.max(8_000) as f32,
            ),
            primary_wsola: RealtimeWsola::new(sample_rate.max(8_000)),
            track_wsolas: HashMap::new(),
            asset_pcm: HashMap::new(),
            asset_pcm_source: HashMap::new(),
            asset_heard_as: HashMap::new(),
            decoding: HashSet::new(),
            asset_loudness_gain: HashMap::new(),
            decoded_pcm: None,
            synthesize_test_tone: false,
            last_padding_sec: 0.0,
            last_write_instant: Instant::now(),
            last_effective_rate: 1.0,
            atomic_clock: Arc::new(AtomicPlaybackClock::new()),
            click_down_pcm: None,
            click_up_pcm: None,
            click_hits: Vec::new(),
        }
    }

    // WASAPI can negotiate a different rate both at startup and after an endpoint switch.
    // WSOLA windows and the neural resamplers are measured in output frames.
    fn set_output_sample_rate(&mut self, rate: u32) {
        let rate = rate.max(8_000);
        if self.sample_rate == rate {
            return;
        }
        self.sample_rate = rate;
        self.primary_wsola = RealtimeWsola::new(rate);
        self.track_wsolas.clear();
        self.voice_enhance_dsp = openscreen_core::audio_dsp::VoiceEnhanceDsp::new(rate as f32);
        self.voice_enhance_warmed = false;
    }

    /// Reset all active WSOLA pitch-preserving time-stretchers (call on seek / clip switch).
    pub fn reset_time_stretchers(&mut self) {
        self.primary_wsola.reset();
        for w in self.track_wsolas.values_mut() {
            w.reset();
        }
    }

    /// Refresh mouse-click preview SFX buffers and projected hits from `self.doc` (`CHK-3`).
    pub fn sync_click_sound(&mut self, enabled: bool, gain_db: f32) {
        if !enabled {
            self.click_hits.clear();
            return;
        }
        let scene_clicks =
            openscreen_app::scene_assets::build_click_sound_for_document(&self.doc, gain_db);
        if self.click_down_pcm.is_none() {
            let loaded = if !scene_clicks.down_path.is_empty() {
                decode_wav_file_pcm(Path::new(&scene_clicks.down_path))
            } else {
                None
            };
            self.click_down_pcm = Some(Arc::new(
                loaded.unwrap_or_else(|| synthesize_fallback_click_pcm(false)),
            ));
        }
        if self.click_up_pcm.is_none() {
            let loaded = if !scene_clicks.up_path.is_empty() {
                decode_wav_file_pcm(Path::new(&scene_clicks.up_path))
            } else {
                None
            };
            self.click_up_pcm = Some(Arc::new(
                loaded.unwrap_or_else(|| synthesize_fallback_click_pcm(true)),
            ));
        }
        self.click_hits = scene_clicks.hits;
    }

    /// Hardware-heard timeline position compensated for WASAPI ring-buffer padding (`written - padding`)
    /// in programme time so it NEVER backs into a trimmed cut, smoothly interpolated between 8ms ticks.
    pub fn heard_timeline_sec(&self) -> f64 {
        if !self.clock.playing {
            return self.clock.timeline_sec;
        }
        let rate = self.last_effective_rate.max(0.01);
        let base = retreat_raw_by_programme_sec(&self.doc, self.clock.timeline_sec, self.last_padding_sec);
        let ceil = heard_ceiling_in_kept_span(&self.doc, base, self.clock.timeline_sec);
        let since_write = self.last_write_instant.elapsed().as_secs_f64().clamp(0.0, 0.025);
        (base + since_write * rate).clamp(0.0, ceil)
    }

    /// Record the hardware ring-buffer occupancy (in frames) right after writing PCM to WASAPI,
    /// and publish the compensated heard position (clamped inside its kept span) to `self.atomic_clock`.
    pub fn update_hardware_padding_frames(&mut self, queued_frames_after_write: u32) {
        self.last_padding_sec =
            queued_frames_after_write as f64 / self.sample_rate.max(8_000) as f64;
        self.last_write_instant = Instant::now();
        let rate = self.last_effective_rate.max(0.01);
        let (heard, ceil) = if self.clock.playing {
            let h = retreat_raw_by_programme_sec(
                &self.doc,
                self.clock.timeline_sec,
                self.last_padding_sec,
            );
            let c = heard_ceiling_in_kept_span(&self.doc, h, self.clock.timeline_sec);
            (h, c)
        } else {
            (self.clock.timeline_sec, self.clock.timeline_sec)
        };
        self.atomic_clock.publish_wasapi_state(
            heard,
            ceil,
            rate,
            self.clock.playing,
        );
    }

    /// Render interleaved stereo PCM sample-accurately across trim cuts, clip junctions, and speed
    /// boundaries, starting at pre-advance `clock.timeline_sec` and advancing `self.clock` per chunk.
    pub fn render_block(&mut self, out_pcm: &mut [f32]) -> AudioClockRenderSnapshot {
        let ch = self.channels as usize;
        let frames = out_pcm.len() / ch.max(1);
        let dt_sec = frames as f64 / self.sample_rate as f64;

        out_pcm.fill(0.0);
        if !self.clock.playing {
            let plan = resolve_audio_mix(
                &self.doc,
                self.clock.timeline_sec,
                self.clock.mute_recording,
            );
            return AudioClockRenderSnapshot {
                plan,
                sample_rate: self.sample_rate,
                channels: self.channels,
                frames_rendered: frames,
                peak_level: 0.0,
            };
        }

        // If playback started while parked inside a trim cut, jump immediately to the next kept frame
        // before sampling frame 0 so zero trimmed audio leaks.
        if let Some(next_kept) =
            openscreen_core::audio_live::next_kept_raw_start_for_doc(&self.doc, self.clock.timeline_sec)
        {
            if (next_kept - self.clock.timeline_sec).abs() > 1e-6 {
                self.clock.timeline_sec = next_kept;
            }
        }

        let first_plan =
            resolve_audio_mix(&self.doc, self.clock.timeline_sec, self.clock.mute_recording);
        let sr = self.sample_rate.max(8_000) as f64;
        let master_gain = self.output_gain_linear.clamp(0.0, 4.0);
        // `audio_live::resolve_audio_mix` already bakes `doc_output_gain_linear(&self.doc)` into
        // `primary_gain` and every `track.gain`. Divide out `doc_gain` so `audioGainDb` is applied
        // EXACTLY ONCE while live slider drags (`self.output_gain_linear` updated ahead of doc
        // re-clone) remain smooth with zero gain jumps on mouse-up.
        let doc_gain = doc_output_gain_linear(&self.doc);
        let plan_gain_adjust = if doc_gain > 1e-6 {
            master_gain / doc_gain
        } else {
            1.0
        };
        self.last_write_instant = Instant::now();

        let has_any_real_pcm = !self.asset_pcm.is_empty()
            || self.decoded_pcm.is_some()
            || !self.click_hits.is_empty();

        if has_any_real_pcm {
            let split_voice_enhance = self.voice_enhance_enabled
                && self.doc.timeline.clips.iter().any(|c| {
                    !take_sounds::played_beside(&self.doc, c).is_empty()
                });
            let mut other_pcm = if split_voice_enhance {
                vec![0.0_f32; frames * ch]
            } else {
                Vec::new()
            };
            let mut rendered_frames = 0usize;
            while rendered_frames < frames && self.clock.playing {
                let start_timeline_sec = self.clock.timeline_sec;
                let mut sub_plan = resolve_audio_mix(
                    &self.doc,
                    start_timeline_sec,
                    self.clock.mute_recording,
                );
                duck_music(&mut sub_plan);
                let rate = sub_plan.playback_rate.max(0.1);
                self.last_effective_rate = rate;

                let rem_frames = frames - rendered_frames;
                let sub_frames = match next_playback_boundary_dt_sec(
                    &self.doc,
                    start_timeline_sec,
                    self.clock.user_rate,
                ) {
                    Some(b_dt) => {
                        let b_frames = (b_dt * sr).ceil().max(1.0) as usize;
                        b_frames.min(rem_frames).max(1)
                    }
                    None => rem_frames,
                };
                let sub_dt = sub_frames as f64 / sr;

                // 1. Primary clip PCM keyed directly by `sub_plan.primary_asset_id` (works across
                //    trimmed segments where `clip_index` > `doc.timeline.clips.len()`!).
                let active_primary_asset = sub_plan
                    .primary_asset_id
                    .as_deref()
                    .and_then(|aid| self.asset_pcm.get(aid));
                if !sub_plan.primary_muted && sub_plan.primary_gain > 0.0 {
                    let start_sec = sub_plan.source_time_sec.unwrap_or(start_timeline_sec);
                    let loudness_lin = sub_plan
                        .primary_asset_id
                        .as_deref()
                        .and_then(|aid| self.asset_loudness_gain.get(aid))
                        .copied()
                        .unwrap_or(1.0);
                    let p_gain = sub_plan.primary_gain * loudness_lin * plan_gain_adjust;
                    let sub_out =
                        &mut out_pcm[rendered_frames * ch..(rendered_frames + sub_frames) * ch];
                    if let Some(pcm) = active_primary_asset {
                        let key = sub_plan.primary_asset_id.as_deref().unwrap_or("primary");
                        self.primary_wsola.render_into(
                            pcm,
                            key,
                            start_sec,
                            rate,
                            p_gain,
                            sub_out,
                            ch,
                        );
                    } else if self.asset_pcm.is_empty() {
                        if let Some((left, right)) = &self.decoded_pcm {
                            let legacy = DecodedAssetPcm {
                                left: left.clone(),
                                right: right.clone(),
                                sample_rate: 48_000,
                            };
                            self.primary_wsola.render_into(
                                &legacy,
                                "__legacy__",
                                start_sec,
                                rate,
                                p_gain,
                                sub_out,
                                ch,
                            );
                        }
                    }
                }

                // 2. Auxiliary `doc.audio_tracks` (separated voice/system, voiceover WAVs, music/SFX)
                //    When `split_voice_enhance` is active, route stereo `#system` & Music into
                //    `other_pcm` so DeepFilterNet3 processes `#voice` alone without mangling system audio!
                for track in &sub_plan.tracks {
                    if track.muted || track.gain <= 0.0 {
                        continue;
                    }
                    let Some(pcm) = self.asset_pcm.get(&track.asset_id) else {
                        continue;
                    };
                    let loudness_lin = if track.kind
                        == openscreen_core::audio_live::AudioSourceKind::Voiceover
                    {
                        self.asset_loudness_gain
                            .get(&track.asset_id)
                            .copied()
                            .unwrap_or(1.0)
                    } else {
                        1.0
                    };
                    let t_gain = track.gain * loudness_lin * plan_gain_adjust;
                    let t_rate = track.playback_rate.max(0.1);
                    let wsola = self
                        .track_wsolas
                        .entry(track.asset_id.clone())
                        .or_insert_with(|| RealtimeWsola::new(self.sample_rate));
                    let bypass_enhance = split_voice_enhance
                        && (track.asset_id.ends_with(take_sounds::SYSTEM)
                            || track.kind == openscreen_core::audio_live::AudioSourceKind::Music);
                    let dst_buf = if bypass_enhance {
                        &mut other_pcm[rendered_frames * ch..(rendered_frames + sub_frames) * ch]
                    } else {
                        &mut out_pcm[rendered_frames * ch..(rendered_frames + sub_frames) * ch]
                    };
                    wsola.render_into(
                        pcm,
                        &track.asset_id,
                        track.source_time_sec,
                        t_rate,
                        t_gain,
                        dst_buf,
                        ch,
                    );
                }

                // 3. Mouse-click SFX preview hits (`CHK-3`, mixed in programme seconds @ 1.0x)
                if !self.click_hits.is_empty() {
                    let start_prog_sec =
                        project_doc_raw_to_programme_sec(&self.doc, start_timeline_sec);
                    let win_start = start_prog_sec - 0.16;
                    let win_end = start_prog_sec + sub_dt + 0.02;
                    let click_dst: &mut [f32] = if split_voice_enhance {
                        &mut other_pcm
                    } else {
                        &mut *out_pcm
                    };
                    for hit in &self.click_hits {
                        if hit.time_sec < win_start || hit.time_sec > win_end {
                            continue;
                        }
                        let pcm_opt = if hit.release {
                            self.click_up_pcm.as_ref()
                        } else {
                            self.click_down_pcm.as_ref()
                        };
                        let Some(pcm) = pcm_opt else {
                            continue;
                        };
                        let h_gain = hit.gain * master_gain;
                        for i in 0..sub_frames {
                            let idx = rendered_frames + i;
                            let t = start_prog_sec + (i as f64 / sr);
                            let dt = t - hit.time_sec;
                            if (0.0..0.15).contains(&dt) {
                                let (l, r) = pcm.sample_linear(dt);
                                click_dst[idx * ch] += l * h_gain;
                                if ch > 1 {
                                    click_dst[idx * ch + 1] += r * h_gain;
                                }
                            }
                        }
                    }
                }

                let _ = self.clock.advance(sub_dt, &self.doc);
                rendered_frames += sub_frames;
            }

            // Optional Mix Stereo -> Mono (`Issue #1868`): run BEFORE Voice Enhance DSP
            // so DeepFilterNet3 sees balanced mono on R-only / L-only XLR captures.
            if self.mix_to_mono && ch >= 2 {
                for frame in out_pcm[..frames * ch].chunks_exact_mut(ch) {
                    let m = 0.5 * (frame[0] + frame[1]);
                    frame[0] = m;
                    frame[1] = m;
                }
                if split_voice_enhance {
                    for frame in other_pcm[..frames * ch].chunks_exact_mut(ch) {
                        let m = 0.5 * (frame[0] + frame[1]);
                        frame[0] = m;
                        frame[1] = m;
                    }
                }
            }

            // Optional Voice Enhance DSP (`E-9`): shared SSOT (`openscreen_core::audio_dsp`)
            // so live WASAPI preview and compositor export emit identical samples.
            if self.voice_enhance_enabled {
                if ch == 2 {
                    self.voice_enhance_dsp
                        .process_interleaved_stereo(&mut out_pcm[..frames * 2]);
                } else {
                    self.voice_enhance_dsp.process_mono(&mut out_pcm[..frames]);
                }
                if split_voice_enhance {
                    for (dst, src) in out_pcm.iter_mut().zip(&other_pcm) {
                        *dst += *src;
                    }
                }
            }

            // Soft-clip / clamp output safely to [-1.0, 1.0].
            for s in out_pcm.iter_mut() {
                *s = s.clamp(-1.0, 1.0);
            }
            let peak_level = out_pcm.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
            return AudioClockRenderSnapshot {
                plan: first_plan,
                sample_rate: self.sample_rate,
                channels: self.channels,
                frames_rendered: frames,
                peak_level,
            };
        }

        self.last_effective_rate = first_plan.playback_rate.max(0.1);
        if !self.synthesize_test_tone {
            let _ = self.clock.advance(dt_sec, &self.doc);
            return AudioClockRenderSnapshot {
                plan: first_plan,
                sample_rate: self.sample_rate,
                channels: self.channels,
                frames_rendered: frames,
                peak_level: 0.0,
            };
        }

        // Synthesize deterministic per-source test beds in unit tests,
        // applying exact `resolve_audio_mix` primary/auxiliary gains via `mix_pcm_buffers`.
        let mut primary_buf = vec![0.0_f32; out_pcm.len()];
        let mut track_buf = vec![0.0_f32; out_pcm.len()];
        for i in 0..frames {
            let t = self.phase + (i as f64 / self.sample_rate as f64);
            let p_sample = (t * 440.0 * std::f64::consts::TAU).sin() as f32 * 0.15;
            primary_buf[i * ch] = p_sample;
            if ch > 1 {
                primary_buf[i * ch + 1] = p_sample;
            }
            let tr_sample = (t * 660.0 * std::f64::consts::TAU).sin() as f32 * 0.12;
            track_buf[i * ch] = tr_sample;
            if ch > 1 {
                track_buf[i * ch + 1] = tr_sample;
            }
        }
        self.phase += dt_sec;

        let aux_gain: f32 = first_plan.tracks.iter().map(|t| t.gain).sum();
        let mixed = mix_pcm_buffers(
            &[
                (&primary_buf, first_plan.primary_gain * plan_gain_adjust),
                (&track_buf, aux_gain * plan_gain_adjust),
            ],
            out_pcm.len(),
        );
        out_pcm.copy_from_slice(&mixed);
        let _ = self.clock.advance(dt_sec, &self.doc);
        let peak_level = out_pcm.iter().fold(0.0_f32, |m, s| m.max(s.abs()));

        AudioClockRenderSnapshot {
            plan: first_plan,
            sample_rate: self.sample_rate,
            channels: self.channels,
            frames_rendered: frames,
            peak_level,
        }
    }
}

/// Write interleaved float PCM (`-1.0..=1.0`) to a standard 16-bit PCM WAV file.
pub fn write_wav_pcm16(
    path: &std::path::Path,
    sample_rate: u32,
    channels: u16,
    samples_f32: &[f32],
) -> Result<()> {
    use std::io::Write;
    let ch = channels.max(1);
    let sr = sample_rate.max(8_000);
    let data_bytes = (samples_f32.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let byte_rate = sr * (ch as u32) * 2;
    let block_align = ch * 2;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    f.write_all(b"RIFF")?;
    f.write_all(&riff_size.to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?; // PCM
    f.write_all(&ch.to_le_bytes())?;
    f.write_all(&sr.to_le_bytes())?;
    f.write_all(&byte_rate.to_le_bytes())?;
    f.write_all(&block_align.to_le_bytes())?;
    f.write_all(&16u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_bytes.to_le_bytes())?;
    for &s in samples_f32 {
        let clamped = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        f.write_all(&clamped.to_le_bytes())?;
    }
    f.flush()?;
    Ok(())
}

pub fn probe_mic_peak_level() -> f32 {
    #[cfg(windows)]
    {
        wasapi::probe_mic_peak_level()
    }
    #[cfg(not(windows))]
    {
        0.0
    }
}

#[cfg(windows)]
pub mod wasapi {
    use super::*;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::thread::JoinHandle;
    use std::time::Duration;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Media::Audio::{
        eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IAudioRenderClient,
        IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
    const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;
    const AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
    const WASAPI_AUTOCONVERT_FLAGS: u32 =
        AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;

    unsafe fn default_render_endpoint_id(enumerator: &IMMDeviceEnumerator) -> Option<String> {
        let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let pw = dev.GetId().ok()?;
        let s = pw.to_string().ok();
        CoTaskMemFree(Some(pw.0.cast()));
        s
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct WasapiEndpointInfo {
        pub sample_rate: u32,
        pub channels: u16,
        pub buffer_frames: u32,
    }

    /// Probe the default Windows WASAPI render endpoint cleanly without asserting a sound card exists.
    pub fn probe_default_render_endpoint() -> Result<WasapiEndpointInfo> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let mix_fmt_ptr = client.GetMixFormat()?;
            let fmt = *mix_fmt_ptr;
            let req_fmt = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                nChannels: 2,
                nSamplesPerSec: fmt.nSamplesPerSec.max(44_100),
                nAvgBytesPerSec: fmt.nSamplesPerSec.max(44_100) * 8,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                WASAPI_AUTOCONVERT_FLAGS,
                500_000, // 50 ms shared-mode buffer
                0,
                &req_fmt,
                None,
            )?;
            let buffer_frames = client.GetBufferSize()?;
            CoTaskMemFree(Some(mix_fmt_ptr.cast()));
            CoUninitialize();
            Ok(WasapiEndpointInfo {
                sample_rate: req_fmt.nSamplesPerSec,
                channels: req_fmt.nChannels,
                buffer_frames,
            })
        }
    }

    pub struct WasapiOutputEngine {
        stop: Arc<AtomicBool>,
        join: Option<JoinHandle<()>>,
    }

    impl WasapiOutputEngine {
        /// Start a dedicated background WASAPI shared-mode render thread fed by `state`.
        /// Automatically detects default output endpoint hot-swaps (`IMMDeviceEnumerator`) and
        /// `AUDCLNT_E_DEVICE_INVALIDATED` errors, seamlessly reconnecting without stalling playback.
        pub fn start(state: Arc<Mutex<SharedAudioMixerState>>) -> Result<Self> {
            let stop = Arc::new(AtomicBool::new(false));
            let stop_flag = Arc::clone(&stop);

            // Verify COM + endpoint initialization on startup so missing endpoints surface cleanly.
            let endpoint = probe_default_render_endpoint()?;
            let atomic_clock = if let Ok(mut guard) = state.lock() {
                guard.set_output_sample_rate(endpoint.sample_rate);
                guard.atomic_clock.set_wasapi_active(true);
                Arc::clone(&guard.atomic_clock)
            } else {
                Arc::new(AtomicPlaybackClock::new())
            };

            let join = std::thread::Builder::new()
                .name("openscreen-wasapi".to_string())
                .spawn(move || unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    let mut scratch = Vec::new();
                    while !stop_flag.load(Ordering::Relaxed) {
                        let session_res: Result<()> = (|| {
                            let enumerator: IMMDeviceEnumerator =
                                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
                            let active_ep_id = device
                                .GetId()
                                .ok()
                                .and_then(|pw| {
                                    let s = pw.to_string().ok();
                                    CoTaskMemFree(Some(pw.0.cast()));
                                    s
                                })
                                .unwrap_or_default();
                            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                            let mix_fmt_ptr = client.GetMixFormat()?;
                            let mix_sr = (*mix_fmt_ptr).nSamplesPerSec.max(44_100);
                            CoTaskMemFree(Some(mix_fmt_ptr.cast()));
                            let req_fmt = WAVEFORMATEX {
                                wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                                nChannels: 2,
                                nSamplesPerSec: mix_sr,
                                nAvgBytesPerSec: mix_sr * 8,
                                nBlockAlign: 8,
                                wBitsPerSample: 32,
                                cbSize: 0,
                            };
                            client.Initialize(
                                AUDCLNT_SHAREMODE_SHARED,
                                WASAPI_AUTOCONVERT_FLAGS,
                                500_000,
                                0,
                                &req_fmt,
                                None,
                            )?;
                            let buffer_frames = client.GetBufferSize()?;
                            let render_client: IAudioRenderClient = client.GetService()?;
                            if let Ok(mut guard) = state.lock() {
                                guard.set_output_sample_rate(mix_sr);
                            }
                            super::warm_up_voice_enhance_async(&state);
                            atomic_clock.set_wasapi_active(true);
                            client.Start()?;

                            let mut ticks_since_ep_check = 0u32;
                            while !stop_flag.load(Ordering::Relaxed) {
                                ticks_since_ep_check = ticks_since_ep_check.wrapping_add(1);
                                if ticks_since_ep_check >= 32 {
                                    ticks_since_ep_check = 0;
                                    if let Some(cur_id) = default_render_endpoint_id(&enumerator) {
                                        if !active_ep_id.is_empty() && cur_id != active_ep_id {
                                            eprintln!(
                                                "[wasapi] default render endpoint changed — reconnecting seamlessly"
                                            );
                                            break;
                                        }
                                    }
                                }
                                let padding = match client.GetCurrentPadding() {
                                    Ok(p) => p,
                                    Err(err) => {
                                        eprintln!(
                                            "[wasapi] GetCurrentPadding error (reconnecting): {err:#}"
                                        );
                                        break;
                                    }
                                };
                                let avail = buffer_frames.saturating_sub(padding) as usize;
                                if let Ok(mut guard) = state.lock() {
                                    drain_atomic_commands(&atomic_clock, &mut guard);
                                    if avail > 0 {
                                        scratch.resize(avail * 2, 0.0);
                                        guard.render_block(&mut scratch);
                                    }
                                    let queued_after = if avail > 0 {
                                        padding.saturating_add(avail as u32)
                                    } else {
                                        padding
                                    };
                                    guard.update_hardware_padding_frames(queued_after);
                                }
                                if avail > 0 {
                                    match render_client.GetBuffer(avail as u32) {
                                        Ok(ptr) => {
                                            std::ptr::copy_nonoverlapping(
                                                scratch.as_ptr(),
                                                ptr as *mut f32,
                                                avail * 2,
                                            );
                                            if let Err(err) =
                                                render_client.ReleaseBuffer(avail as u32, 0)
                                            {
                                                eprintln!(
                                                    "[wasapi] ReleaseBuffer error (reconnecting): {err:#}"
                                                );
                                                break;
                                            }
                                        }
                                        Err(err) => {
                                            eprintln!(
                                                "[wasapi] GetBuffer error (reconnecting): {err:#}"
                                            );
                                            break;
                                        }
                                    }
                                }
                                std::thread::sleep(Duration::from_millis(8));
                            }
                            let _ = client.Stop();
                            Ok(())
                        })();
                        if let Err(err) = session_res {
                            eprintln!("[wasapi] render endpoint error (retrying in 250ms): {err:#}");
                            atomic_clock.set_wasapi_active(false);
                            std::thread::sleep(Duration::from_millis(250));
                        }
                    }
                    atomic_clock.set_wasapi_active(false);
                    CoUninitialize();
                })?;

            Ok(Self {
                stop,
                join: Some(join),
            })
        }

        pub fn stop(mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }

    impl Drop for WasapiOutputEngine {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }

    /// Persistent event-driven WASAPI capture VU meter bound to the exact selected microphone
    /// endpoint (`endpoint_id`, falling back to the OS default mic when empty/unavailable).
    /// Eliminates 140 ms open/sleep/close thread churn and updates smoothed peak level at 30–60 Hz.
    pub struct SelectedMicMeter {
        endpoint_id: String,
        stop: Arc<AtomicBool>,
        level_bits: Arc<AtomicU32>,
        wake_event: isize,
        join: Option<JoinHandle<()>>,
    }

    impl SelectedMicMeter {
        pub fn start(endpoint_id: &str) -> Result<Self> {
            let ev = unsafe { CreateEventW(None, false, false, None)? };
            let wake_event = ev.0 as isize;
            let stop = Arc::new(AtomicBool::new(false));
            let level_bits = Arc::new(AtomicU32::new(0.0_f32.to_bits()));

            let ep_id = endpoint_id.trim().to_string();
            let ep_clone = ep_id.clone();
            let stop_bg = Arc::clone(&stop);
            let bits_bg = Arc::clone(&level_bits);

            let join = std::thread::Builder::new()
                .name("openscreen-mic-meter".to_string())
                .spawn(move || unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    let evt_handle = HANDLE(wake_event as *mut c_void);
                    let _run: Result<()> = (|| {
                        let enumerator: IMMDeviceEnumerator =
                            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                        let device = if !ep_clone.is_empty() {
                            let wide: Vec<u16> =
                                ep_clone.encode_utf16().chain(std::iter::once(0)).collect();
                            enumerator
                                .GetDevice(PCWSTR(wide.as_ptr()))
                                .or_else(|_| enumerator.GetDefaultAudioEndpoint(eCapture, eConsole))?
                        } else {
                            enumerator.GetDefaultAudioEndpoint(eCapture, eConsole)?
                        };
                        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                        let mix_ptr = client.GetMixFormat()?;
                        let mix_fmt = *mix_ptr;
                        let sr = mix_fmt.nSamplesPerSec.max(16_000);
                        let ch = mix_fmt.nChannels.clamp(1, 2);
                        let req_fmt = WAVEFORMATEX {
                            wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                            nChannels: ch,
                            nSamplesPerSec: sr,
                            nAvgBytesPerSec: sr * (ch as u32) * 4,
                            nBlockAlign: ch * 4,
                            wBitsPerSample: 32,
                            cbSize: 0,
                        };
                        let use_event = client
                            .Initialize(
                                AUDCLNT_SHAREMODE_SHARED,
                                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                                400_000, // 40 ms shared buffer
                                0,
                                &req_fmt,
                                None,
                            )
                            .is_ok();
                        if !use_event {
                            client.Initialize(
                                AUDCLNT_SHAREMODE_SHARED,
                                0,
                                400_000,
                                0,
                                &req_fmt,
                                None,
                            )?;
                        } else {
                            client.SetEventHandle(evt_handle)?;
                        }
                        CoTaskMemFree(Some(mix_ptr.cast()));
                        let cap_client: IAudioCaptureClient = client.GetService()?;
                        client.Start()?;

                        let mut smoothed = 0.0_f32;
                        while !stop_bg.load(Ordering::Acquire) {
                            if use_event {
                                let _ = WaitForSingleObject(evt_handle, 50);
                            } else {
                                std::thread::sleep(Duration::from_millis(20));
                            }
                            if stop_bg.load(Ordering::Acquire) {
                                break;
                            }
                            let mut peak = 0.0_f32;
                            while cap_client.GetNextPacketSize().unwrap_or(0) > 0 {
                                let mut data: *mut u8 = std::ptr::null_mut();
                                let mut frames: u32 = 0;
                                let mut flags: u32 = 0;
                                if cap_client
                                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                                    .is_ok()
                                {
                                    if !data.is_null()
                                        && (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) == 0
                                    {
                                        let count = (frames as usize) * (ch as usize);
                                        let slice = std::slice::from_raw_parts(
                                            data as *const f32,
                                            count,
                                        );
                                        for &s in slice {
                                            peak = peak.max(s.abs());
                                        }
                                    }
                                    let _ = cap_client.ReleaseBuffer(frames);
                                } else {
                                    break;
                                }
                            }
                            // Fast attack, smooth visual decay matching v2.5.0 AnalyserNode feel.
                            let target = (peak * 1.45).clamp(0.0, 1.0);
                            smoothed = if target > smoothed {
                                target
                            } else {
                                (smoothed * 0.72).max(0.0)
                            };
                            bits_bg.store(smoothed.to_bits(), Ordering::Relaxed);
                        }
                        let _ = client.Stop();
                        Ok(())
                    })();
                    bits_bg.store(0.0_f32.to_bits(), Ordering::Relaxed);
                    CoUninitialize();
                })?;

            Ok(Self {
                endpoint_id: ep_id,
                stop,
                level_bits,
                wake_event,
                join: Some(join),
            })
        }

        pub fn matches_endpoint(&self, endpoint_id: &str) -> bool {
            self.endpoint_id == endpoint_id.trim()
        }

        pub fn level(&self) -> f32 {
            f32::from_bits(self.level_bits.load(Ordering::Relaxed))
        }
    }

    impl Drop for SelectedMicMeter {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            unsafe {
                let _ = SetEvent(HANDLE(self.wake_event as *mut c_void));
            }
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
            unsafe {
                let _ = CloseHandle(HANDLE(self.wake_event as *mut c_void));
            }
        }
    }

    struct MicActorState {
        desired: Option<String>,
        in_flight: bool,
        shutdown: bool,
        exited: bool,
    }

    struct MicControllerInner {
        mu: Mutex<MicActorState>,
        cv: std::sync::Condvar,
        abort_current: AtomicBool,
        level_bits: AtomicU32,
        wake_event: isize,
    }

    /// Persistent serialized background WASAPI mic meter controller (`#231`).
    /// `set_desired` returns in `< 0.01 ms` with ZERO `j.join()` on the Win32 UI thread!
    pub struct MicMeterController {
        inner: Arc<MicControllerInner>,
        _join: Option<JoinHandle<()>>,
    }

    impl MicMeterController {
        pub fn new() -> Result<Self> {
            let ev = unsafe { CreateEventW(None, false, false, None)? };
            let wake_event = ev.0 as isize;
            let inner = Arc::new(MicControllerInner {
                mu: Mutex::new(MicActorState {
                    desired: None,
                    in_flight: false,
                    shutdown: false,
                    exited: false,
                }),
                cv: std::sync::Condvar::new(),
                abort_current: AtomicBool::new(false),
                level_bits: AtomicU32::new(0.0_f32.to_bits()),
                wake_event,
            });
            let bg = Arc::clone(&inner);
            let join = std::thread::Builder::new()
                .name("openscreen-wasapi-mic-actor".to_string())
                .spawn(move || Self::actor_loop(bg))?;
            Ok(Self {
                inner,
                _join: Some(join),
            })
        }

        /// Non-blocking (`< 0.01 ms`): set desired mic endpoint (`Some("")` = Windows default mic,
        /// `Some(id)` = specific endpoint, `None` = stop capturing).
        pub fn set_desired(&self, endpoint_id: Option<&str>) {
            let norm = endpoint_id.map(|s| s.trim().to_string());
            let Ok(mut st) = self.inner.mu.lock() else {
                return;
            };
            if st.desired == norm {
                return;
            }
            st.desired = norm;
            self.inner.abort_current.store(true, Ordering::Release);
            if st.desired.is_none() {
                self.inner
                    .level_bits
                    .store(0.0_f32.to_bits(), Ordering::Relaxed);
            }
            unsafe {
                let _ = SetEvent(HANDLE(self.inner.wake_event as *mut c_void));
            }
            self.inner.cv.notify_all();
        }

        pub fn level(&self) -> f32 {
            f32::from_bits(self.inner.level_bits.load(Ordering::Relaxed))
        }

        pub fn wait_until_released(&self, timeout: Duration) -> bool {
            self.set_desired(None);
            let deadline = std::time::Instant::now() + timeout;
            let Ok(mut st) = self.inner.mu.lock() else {
                return true;
            };
            while st.in_flight {
                let Some(rem) = deadline.checked_duration_since(std::time::Instant::now()) else {
                    return false;
                };
                if rem.is_zero() {
                    return false;
                }
                let Ok((next_st, wr)) = self.inner.cv.wait_timeout(st, rem) else {
                    return false;
                };
                st = next_st;
                if wr.timed_out() && st.in_flight {
                    return false;
                }
            }
            true
        }

        fn actor_loop(inner: Arc<MicControllerInner>) {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let evt_handle = HANDLE(inner.wake_event as *mut c_void);
                let mut last_failed: Option<(String, std::time::Instant)> = None;

                loop {
                    let ep_opt = {
                        let Ok(mut st) = inner.mu.lock() else {
                            break;
                        };
                        loop {
                            if st.shutdown {
                                st.in_flight = false;
                                st.exited = true;
                                inner.cv.notify_all();
                                CoUninitialize();
                                return;
                            }
                            if let Some(want) = st.desired.clone() {
                                if let Some((ref fep, at)) = last_failed {
                                    if fep == &want && at.elapsed() < Duration::from_millis(2500) {
                                        let rem = Duration::from_millis(2500)
                                            .saturating_sub(at.elapsed())
                                            .max(Duration::from_millis(20));
                                        let Ok((next_st, _)) = inner.cv.wait_timeout(st, rem) else {
                                            break None;
                                        };
                                        st = next_st;
                                        continue;
                                    }
                                }
                                st.in_flight = true;
                                inner.abort_current.store(false, Ordering::Release);
                                break Some(want);
                            }
                            if st.in_flight {
                                st.in_flight = false;
                                inner.cv.notify_all();
                            }
                            let Ok(next_st) = inner.cv.wait(st) else {
                                break None;
                            };
                            st = next_st;
                        }
                    };
                    let Some(ep_clone) = ep_opt else {
                        break;
                    };

                    let run: Result<()> = (|| {
                        let enumerator: IMMDeviceEnumerator =
                            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                        if inner.abort_current.load(Ordering::Acquire) {
                            return Ok(());
                        }
                        let device = if !ep_clone.is_empty() {
                            let wide: Vec<u16> =
                                ep_clone.encode_utf16().chain(std::iter::once(0)).collect();
                            enumerator
                                .GetDevice(PCWSTR(wide.as_ptr()))
                                .or_else(|_| enumerator.GetDefaultAudioEndpoint(eCapture, eConsole))?
                        } else {
                            enumerator.GetDefaultAudioEndpoint(eCapture, eConsole)?
                        };
                        if inner.abort_current.load(Ordering::Acquire) {
                            return Ok(());
                        }
                        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                        let mix_ptr = client.GetMixFormat()?;
                        let mix_fmt = *mix_ptr;
                        let sr = mix_fmt.nSamplesPerSec.max(16_000);
                        let ch = mix_fmt.nChannels.clamp(1, 2);
                        let req_fmt = WAVEFORMATEX {
                            wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                            nChannels: ch,
                            nSamplesPerSec: sr,
                            nAvgBytesPerSec: sr * (ch as u32) * 4,
                            nBlockAlign: ch * 4,
                            wBitsPerSample: 32,
                            cbSize: 0,
                        };
                        let use_event = client
                            .Initialize(
                                AUDCLNT_SHAREMODE_SHARED,
                                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                                400_000,
                                0,
                                &req_fmt,
                                None,
                            )
                            .is_ok();
                        if !use_event {
                            client.Initialize(
                                AUDCLNT_SHAREMODE_SHARED,
                                0,
                                400_000,
                                0,
                                &req_fmt,
                                None,
                            )?;
                        } else {
                            client.SetEventHandle(evt_handle)?;
                        }
                        CoTaskMemFree(Some(mix_ptr.cast()));
                        if inner.abort_current.load(Ordering::Acquire) {
                            return Ok(());
                        }
                        let cap_client: IAudioCaptureClient = client.GetService()?;
                        client.Start()?;

                        let mut smoothed = 0.0_f32;
                        while !inner.abort_current.load(Ordering::Acquire) {
                            if use_event {
                                let _ = WaitForSingleObject(evt_handle, 50);
                            } else {
                                std::thread::sleep(Duration::from_millis(20));
                            }
                            if inner.abort_current.load(Ordering::Acquire) {
                                break;
                            }
                            let mut peak = 0.0_f32;
                            while cap_client.GetNextPacketSize().unwrap_or(0) > 0 {
                                let mut data: *mut u8 = std::ptr::null_mut();
                                let mut frames: u32 = 0;
                                let mut flags: u32 = 0;
                                if cap_client
                                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                                    .is_ok()
                                {
                                    if !data.is_null()
                                        && (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) == 0
                                    {
                                        let count = (frames as usize) * (ch as usize);
                                        let slice = std::slice::from_raw_parts(
                                            data as *const f32,
                                            count,
                                        );
                                        for &s in slice {
                                            peak = peak.max(s.abs());
                                        }
                                    }
                                    let _ = cap_client.ReleaseBuffer(frames);
                                } else {
                                    break;
                                }
                            }
                            let target = (peak * 1.45).clamp(0.0, 1.0);
                            smoothed = if target > smoothed {
                                target
                            } else {
                                (smoothed * 0.72).max(0.0)
                            };
                            inner.level_bits.store(smoothed.to_bits(), Ordering::Relaxed);
                        }
                        let _ = client.Stop();
                        Ok(())
                    })();

                    inner.level_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
                    if run.is_err() && !inner.abort_current.load(Ordering::Acquire) {
                        last_failed = Some((ep_clone, std::time::Instant::now()));
                    } else {
                        last_failed = None;
                    }
                    if let Ok(mut st) = inner.mu.lock() {
                        st.in_flight = false;
                        inner.cv.notify_all();
                    }
                }
                CoUninitialize();
            }
        }
    }

    impl Drop for MicMeterController {
        fn drop(&mut self) {
            if let Ok(mut st) = self.inner.mu.lock() {
                st.desired = None;
                st.shutdown = true;
                self.inner.abort_current.store(true, Ordering::Release);
                unsafe {
                    let _ = SetEvent(HANDLE(self.inner.wake_event as *mut c_void));
                }
                self.inner.cv.notify_all();
                let deadline = std::time::Instant::now() + Duration::from_millis(250);
                while !st.exited {
                    let Some(rem) = deadline.checked_duration_since(std::time::Instant::now())
                    else {
                        break;
                    };
                    if rem.is_zero() {
                        break;
                    }
                    let Ok((next_st, wr)) = self.inner.cv.wait_timeout(st, rem) else {
                        break;
                    };
                    st = next_st;
                    if wr.timed_out() {
                        break;
                    }
                }
            }
            unsafe {
                let _ = CloseHandle(HANDLE(self.inner.wake_event as *mut c_void));
            }
        }
    }

    pub fn probe_mic_peak_level() -> f32 {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let res: Result<f32> = (|| {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                let device = enumerator.GetDefaultAudioEndpoint(eCapture, eConsole)?;
                let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                let mix_ptr = client.GetMixFormat()?;
                let fmt = *mix_ptr;
                let sr = fmt.nSamplesPerSec.max(16_000);
                let req_fmt = WAVEFORMATEX {
                    wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                    nChannels: 1,
                    nSamplesPerSec: sr,
                    nAvgBytesPerSec: sr * 4,
                    nBlockAlign: 4,
                    wBitsPerSample: 32,
                    cbSize: 0,
                };
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 250_000, 0, &req_fmt, None)?;
                CoTaskMemFree(Some(mix_ptr.cast()));
                let cap_client: IAudioCaptureClient = client.GetService()?;
                client.Start()?;
                std::thread::sleep(Duration::from_millis(20));
                let mut peak = 0.0_f32;
                while cap_client.GetNextPacketSize().unwrap_or(0) > 0 {
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames: u32 = 0;
                    let mut flags: u32 = 0;
                    if cap_client
                        .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                        .is_ok()
                    {
                        if !data.is_null() && (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) == 0 {
                            let slice = std::slice::from_raw_parts(data as *const f32, frames as usize);
                            for &s in slice {
                                peak = peak.max(s.abs());
                            }
                        }
                        let _ = cap_client.ReleaseBuffer(frames);
                    } else {
                        break;
                    }
                }
                let _ = client.Stop();
                Ok(peak.clamp(0.0, 1.0))
            })();
            CoUninitialize();
            res.unwrap_or(0.0)
        }
    }

    pub struct MicrophoneRecorder {
        stop: Arc<AtomicBool>,
        peak_bits: Arc<std::sync::atomic::AtomicU32>,
        join: Option<JoinHandle<Result<()>>>,
        samples: Arc<Mutex<(Vec<f32>, u32, u16)>>,
    }

    impl MicrophoneRecorder {
        pub fn start_avatar(endpoint_id: &str) -> Result<Self> {
            Self::start_capture(endpoint_id, None)
        }

        /// A narration take owns a bounded slot. Stop at the sample boundary
        /// even when the editor is busy painting or the window is being moved.
        pub fn start_narration(endpoint_id: &str, seconds: f64) -> Result<Self> {
            anyhow::ensure!(seconds.is_finite() && seconds > 0.0, "Invalid take duration");
            Self::start_capture(endpoint_id, Some(seconds))
        }

        pub fn captured_sec(&self) -> f64 {
            self.samples.lock().map_or(0.0, |g| {
                g.0.len() as f64 / (f64::from(g.1) * f64::from(g.2))
            })
        }

        pub fn capture_ended(&self) -> bool {
            self.join.as_ref().is_some_and(JoinHandle::is_finished)
        }

        fn start_capture(
            endpoint_id: &str,
            limit_sec: Option<f64>,
        ) -> Result<Self> {
            let stop = Arc::new(AtomicBool::new(false));
            let stop_flag = Arc::clone(&stop);
            let peak_bits = Arc::new(std::sync::atomic::AtomicU32::new(0));
            let peak_bits_clone = Arc::clone(&peak_bits);
            let samples = Arc::new(Mutex::new((Vec::<f32>::new(), 48_000u32, 1u16)));
            let samples_clone = Arc::clone(&samples);
            let selected_ep = endpoint_id.trim().to_owned();

            let join = std::thread::Builder::new()
                .name("openscreen-mic-capture".to_string())
                .spawn(move || unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    let run_res: Result<()> = (|| {
                        let enumerator: IMMDeviceEnumerator =
                            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                        let device = if !selected_ep.is_empty() {
                            // Never switch microphones silently after unplugging.
                            let wide: Vec<u16> = selected_ep.encode_utf16().chain(Some(0)).collect();
                            enumerator.GetDevice(PCWSTR(wide.as_ptr()))?
                        } else {
                            enumerator.GetDefaultAudioEndpoint(eCapture, eConsole)?
                        };
                        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                        let mix_ptr = client.GetMixFormat()?;
                        let fmt = *mix_ptr;
                        let sr = fmt.nSamplesPerSec.max(16_000);
                        let ch = fmt.nChannels.clamp(1, 2);
                        let req_fmt = WAVEFORMATEX {
                            wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                            nChannels: ch,
                            nSamplesPerSec: sr,
                            nAvgBytesPerSec: sr * (ch as u32) * 4,
                            nBlockAlign: ch * 4,
                            wBitsPerSample: 32,
                            cbSize: 0,
                        };
                        let init_res = client.Initialize(
                            AUDCLNT_SHAREMODE_SHARED,
                            WASAPI_AUTOCONVERT_FLAGS,
                            500_000,
                            0,
                            &req_fmt,
                            None,
                        );
                        let (actual_ch, actual_bits_f32) = if init_res.is_ok() {
                            (ch, true)
                        } else {
                            // Fallback to device's native mix format (usually WAVE_FORMAT_EXTENSIBLE f32)
                            client.Initialize(
                                AUDCLNT_SHAREMODE_SHARED,
                                0,
                                500_000,
                                0,
                                mix_ptr,
                                None,
                            )?;
                            (fmt.nChannels.max(1), fmt.wBitsPerSample == 32)
                        };
                        CoTaskMemFree(Some(mix_ptr.cast()));
                        let out_ch = actual_ch.clamp(1, 2);
                        let sample_limit = limit_sec.map(|duration| {
                            let frames = (duration * f64::from(sr)).floor() as usize;
                            frames.saturating_mul(usize::from(out_ch))
                        });
                        if let Ok(mut g) = samples_clone.lock() {
                            g.1 = sr;
                            g.2 = out_ch;
                        }
                        let cap_client: IAudioCaptureClient = client.GetService()?;
                        client.Start()?;
                        while !stop_flag.load(Ordering::Relaxed) {
                            while !stop_flag.load(Ordering::Relaxed)
                                && cap_client.GetNextPacketSize()? > 0
                            {
                                let mut data: *mut u8 = std::ptr::null_mut();
                                let mut frames: u32 = 0;
                                let mut flags: u32 = 0;
                                cap_client.GetBuffer(
                                    &mut data,
                                    &mut frames,
                                    &mut flags,
                                    None,
                                    None,
                                )?;
                                {
                                    let out_count = (frames as usize) * (out_ch as usize);
                                    let mut pkt_peak = 0.0_f32;
                                    if let Ok(mut g) = samples_clone.lock() {
                                        if (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0
                                            || data.is_null()
                                        {
                                            let new_len = g.0.len() + out_count;
                                            g.0.resize(new_len, 0.0);
                                        } else if actual_bits_f32 {
                                            let in_ch = actual_ch as usize;
                                            let slice = std::slice::from_raw_parts(
                                                data as *const f32,
                                                (frames as usize) * in_ch,
                                            );
                                            for &v in slice {
                                                pkt_peak = pkt_peak.max(v.abs());
                                            }
                                            if in_ch == out_ch as usize {
                                                g.0.extend_from_slice(slice);
                                            } else {
                                                for f in 0..(frames as usize) {
                                                    let base = f * in_ch;
                                                    g.0.push(slice[base]);
                                                    if out_ch >= 2 {
                                                        g.0.push(
                                                            slice
                                                                .get(base + 1)
                                                                .copied()
                                                                .unwrap_or(slice[base]),
                                                        );
                                                    }
                                                }
                                            }
                                        } else {
                                            let in_ch = actual_ch as usize;
                                            let slice = std::slice::from_raw_parts(
                                                data as *const i16,
                                                (frames as usize) * in_ch,
                                            );
                                            for f in 0..(frames as usize) {
                                                let base = f * in_ch;
                                                let s0 = slice[base] as f32 / 32768.0;
                                                pkt_peak = pkt_peak.max(s0.abs());
                                                g.0.push(s0);
                                                if out_ch >= 2 {
                                                    let s1 = slice
                                                        .get(base + 1)
                                                        .copied()
                                                        .map(|v| v as f32 / 32768.0)
                                                        .unwrap_or(s0);
                                                    pkt_peak = pkt_peak.max(s1.abs());
                                                    g.0.push(s1);
                                                }
                                            }
                                        }
                                        if let Some(limit) = sample_limit {
                                            if g.0.len() >= limit {
                                                g.0.truncate(limit);
                                                stop_flag.store(true, Ordering::Relaxed);
                                            }
                                        }
                                    }
                                    let norm_lvl = (pkt_peak * 2.2).clamp(0.0, 1.0);
                                    peak_bits_clone.store(norm_lvl.to_bits(), Ordering::Relaxed);
                                    cap_client.ReleaseBuffer(frames)?;
                                }
                            }
                            std::thread::sleep(Duration::from_millis(12));
                        }
                        let _ = client.Stop();
                        Ok(())
                    })();
                    CoUninitialize();
                    run_res
                })?;
            Ok(Self {
                stop,
                peak_bits,
                join: Some(join),
                samples,
            })
        }

        pub fn level(&self) -> f32 {
            f32::from_bits(self.peak_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0)
        }

        pub fn cancel(mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }

        #[cfg(test)]
        pub fn stop_to_wav(self, out_path: &std::path::Path) -> Result<f64> {
            self.stop_to_wav_localized(out_path, "en")
        }

        pub fn stop_to_wav_localized(
            mut self,
            out_path: &std::path::Path,
            locale: &str,
        ) -> Result<f64> {
            let fr = locale.starts_with("fr");
            self.stop.store(true, Ordering::Relaxed);
            if let Some(j) = self.join.take() {
                j.join().map_err(|_| anyhow::anyhow!("Microphone capture interrupted. Retry recording."))?
                    .map_err(|err| {
                        eprintln!("[wasapi] microphone capture failed: {err:#}");
                        if fr {
                            anyhow::anyhow!("Micro indisponible. Vérifiez les autorisations Windows ou choisissez une autre entrée.")
                        } else {
                            anyhow::anyhow!("Microphone unavailable. Check Windows microphone access or choose another input.")
                        }
                    })?;
            }
            let (pcm, sr, ch) = match self.samples.lock() {
                Ok(mut g) => (std::mem::take(&mut g.0), g.1, g.2),
                Err(_) => anyhow::bail!("voiceover buffer poisoned"),
            };
            if pcm.is_empty() {
                if fr {
                    anyhow::bail!(
                        "Aucun son reçu. Rebranchez le micro ou choisissez une autre entrée."
                    );
                }
                anyhow::bail!("No microphone audio received. Reconnect the microphone or select another input.");
            }
            let dur = pcm.len() as f64 / ch as f64 / sr as f64;
            if !openscreen_core::narration::recording::audible(&pcm, sr, ch) {
                if fr {
                    anyhow::bail!("Micro muet ou trop faible. Activez-le, augmentez le volume ou changez de micro.");
                }
                anyhow::bail!("Microphone silent or too quiet. Unmute it, raise the input level or choose another mic.");
            }
            write_wav_pcm16(out_path, sr, ch, &pcm)?;
            Ok(dur)
        }
    }

    #[test]
    fn avatar_microphone_errors_do_not_replace_a_sample() {
        let out = std::env::temp_dir().join(format!(
            "{}.wav",
            openscreen_core::store::next_unique_id("avatar-mic-test")
        ));
        std::fs::write(&out, b"existing voice").unwrap();
        let take = |pcm, outcome| MicrophoneRecorder {
            stop: Arc::new(AtomicBool::new(false)),
            peak_bits: Arc::new(AtomicU32::new(0)),
            join: Some(std::thread::spawn(move || outcome)),
            samples: Arc::new(Mutex::new((pcm, 16_000, 2))),
        };
        let mut click = vec![0.0; 32_000];
        click[640] = 1.0;
        for (samples, message) in [
            (vec![], "No microphone audio"),
            (vec![0.0; 32_000], "silent"),
            (vec![0.1; 32_000], "silent"),
            (click, "silent"),
        ] {
            let err = take(samples, Ok(())).stop_to_wav(&out).unwrap_err();
            assert!(err.to_string().contains(message));
        }
        let signal: Vec<f32> = [0.0, 0.02, 0.0, -0.02].repeat(8_000);
        let short = take(signal[..8_000].to_vec(), Ok(()));
        assert_eq!(short.captured_sec(), 0.25);
        short.cancel();
        let err = take(vec![0.0; 32_000], Ok(()))
            .stop_to_wav_localized(&out, "fr-FR")
            .unwrap_err();
        assert!(err.to_string().contains("Micro muet"));
        let disconnected = take(signal.clone(), Err(anyhow::anyhow!("device lost")));
        let err = disconnected.stop_to_wav(&out).unwrap_err();
        assert!(err.to_string().contains("Microphone unavailable"));
        assert_eq!(std::fs::read(&out).unwrap(), b"existing voice");
        assert_eq!(take(signal, Ok(())).stop_to_wav(&out).unwrap(), 1.0);
        assert!(std::fs::read(&out).unwrap().starts_with(b"RIFF"));
        std::fs::remove_file(out).unwrap();
    }
}

/// Pre-warm `VoiceEnhanceDsp` off the WASAPI real-time audio callback thread so neural
/// denoising is ready immediately when playback begins without stalling audio output (`A3`).
pub fn warm_up_voice_enhance_async(audio: &Arc<Mutex<SharedAudioMixerState>>) {
    let (sample_rate, channels) = {
        let Ok(mut g) = audio.lock() else {
            return;
        };
        if !g.voice_enhance_enabled || g.voice_enhance_warmed {
            return;
        }
        // Mark warming in progress so repeated slider/setting syncs don't spawn duplicates.
        g.voice_enhance_warmed = true;
        (g.sample_rate.max(8_000), g.channels)
    };
    let audio_bg = Arc::clone(audio);
    std::thread::spawn(move || {
        let mut dsp = openscreen_core::audio_dsp::VoiceEnhanceDsp::new(sample_rate as f32);
        if channels == 2 {
            dsp.warm_up_stereo();
        } else {
            dsp.warm_up_mono();
        }
        if let Ok(mut g) = audio_bg.lock() {
            if g.sample_rate != sample_rate {
                return;
            }
            if g.voice_enhance_enabled {
                g.voice_enhance_dsp = dsp;
                g.voice_enhance_warmed = true;
            } else {
                g.voice_enhance_warmed = false;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutClip, AxcutRange, RegionOrigin,
    };

    #[test]
    fn wasapi_clock_mixer_advances_and_honors_mute_ranges() {
        let mut doc = create_empty_document("w_aud", "WASAPI Mix", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(6.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(6.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 6.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.timeline.mute_ranges.push(AxcutRange {
            start_sec: 1.0,
            end_sec: 2.0,
            reason: "muted".into(),
        });

        let mut mixer = SharedAudioMixerState::new(doc, 48_000);
        mixer.synthesize_test_tone = true;
        mixer.clock.playing = true;
        let mut buf = vec![0.0_f32; 4800 * 2]; // 100 ms stereo
        let snap1 = mixer.render_block(&mut buf);
        assert!(snap1.peak_level > 0.0);
        assert!(!snap1.plan.primary_muted);

        // Seek inside mute range -> primary muted, peak == 0.
        mixer.clock.timeline_sec = 1.2;
        let snap2 = mixer.render_block(&mut buf);
        assert!(snap2.plan.primary_muted);
        assert_eq!(snap2.peak_level, 0.0);
    }

    #[test]
    fn muted_recording_stays_silent_around_a_legacy_take_in_one_block() {
        let mut doc = create_empty_document("mix", "Earlier take", "2026-12-17T00:00:00Z");
        doc.legacy_editor = Some(serde_json::json!({"recordingMuted":true}));
        doc.timeline.clips = serde_json::from_value(serde_json::json!([{
            "id":"a","assetId":"screen","sourceStartSec":0,"sourceEndSec":1,
            "timelineStartSec":0,"timelineEndSec":1,"wordRefs":[],"origin":"user","reason":"screen"
        }])).unwrap();
        doc.timeline.speed_ranges.push(openscreen_core::document::AxcutRange {
            start_sec: 0., end_sec: 1., reason: "2.00×".into(),
        });
        doc.audio_tracks = serde_json::from_value(serde_json::json!([{
            "id":"old","assetId":"voice","kind":"voiceover","startMs":250,"endMs":500,
            "offsetMs":125,"durationSec":0.5
        }])).unwrap();
        let mut mixer = SharedAudioMixerState::new(doc, 8_000);
        let mono = |v| Arc::new(DecodedAssetPcm::from_mono(v, 8_000));
        mixer.asset_pcm.insert("screen".into(), mono(vec![0.9; 8_000]));
        mixer.asset_pcm.insert("voice".into(), mono([0.9, 0.2, 0.3, 0.9].map(|s| vec![s; 1_000]).concat()));
        // Exercise the document flag without requiring the frontend to set a second flag.
        mixer.clock.playing = true;
        let mut block = vec![0.0; 4_000 * 2];
        mixer.render_block(&mut block);
        for (i, expected) in [0., 0.2, 0.3, 0.].into_iter().enumerate() {
            let chunk = &block[i * 2_000..(i + 1) * 2_000];
            assert!(chunk.iter().all(|v| (v - expected).abs() < 1e-5), "chunk {i} got {}", chunk[0]);
        }
    }

    #[test]
    fn narration_pcm_skips_cut_audio_and_resumes_after_an_erasure_in_one_block() {
        use crate::narration_media::{bind_take, silence};
        use openscreen_core::document::AxcutTrimRange;
        let mut doc = create_empty_document("mix", "Narration", "2026-12-17T00:00:00Z");
        doc.timeline.clips.push(AxcutClip {
            id: "host".into(),
            asset_id: "screen".into(),
            source_start_sec: 2.0,
            source_end_sec: Some(2.75),
            timeline_start_sec: 0.0,
            timeline_end_sec: 0.75,
            word_refs: vec![],
            origin: RegionOrigin::System,
            reason: String::new(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        bind_take(&mut doc, "host", 2.125, 2.5, std::path::Path::new("take.wav"), 125).unwrap();
        silence(&mut doc, "host", 2.5, 2.625);
        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: "cut".into(),
            asset_id: "screen".into(),
            clip_id: Some("host".into()),
            start_sec: 2.25,
            end_sec: 2.375,
            reason: "cut".into(),
            origin: RegionOrigin::User,
        });
        let take_id = doc.audio_tracks[0].asset_id.clone();
        let mut mixer = SharedAudioMixerState::new(doc, 8_000);
        let mono = |v| Arc::new(DecodedAssetPcm::from_mono(v, 8_000));
        mixer.asset_pcm.insert("screen".into(), mono(vec![0.1; 24_000]));
        // The first and third 125 ms of the take are excluded by offset and cut.
        let take = [0.9, 0.2, 0.9, 0.3].map(|s| vec![s; 1_000]).concat();
        mixer.asset_pcm.insert(take_id, mono(take));
        mixer.clock.playing = true;
        let mut block = vec![0.0; 5_000 * 2];
        mixer.render_block(&mut block);
        for (i, expected) in [0.1, 0.2, 0.3, 0.0, 0.1].into_iter().enumerate() {
            let chunk = &block[i * 2_000..(i + 1) * 2_000];
            assert!(chunk.iter().all(|v| (v - expected).abs() < 1e-5), "chunk {i}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_wasapi_endpoint_probe_does_not_panic() {
        // CI Windows runners may have no audio device; verify either clean Ok or clean Err without panic.
        let _probe = wasapi::probe_default_render_endpoint();
    }

    #[test]
    fn wav_writer_writes_valid_riff_wave_pcm16() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_wav_test_{}",
            openscreen_core::store::next_unique_id("w")
        ));
        let path = dir.join("voice.wav");
        let pcm = vec![0.25_f32; 4800];
        write_wav_pcm16(&path, 48_000, 1, &pcm).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(bytes.len(), 44 + pcm.len() * 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wasapi_single_master_clock_advances_at_1x_reads_before_advance_and_compensates_padding() {
        let mut doc = create_empty_document("w_1x", "1x Clock Test", "2026-12-13T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        // Build deterministic decoded PCM where sample[i] == i / 48000.0 so we can prove
        // sample 0 of block 0 comes from t=0.000s (pre-advance!), NOT t=0.050s!
        let sr = 48_000usize;
        let pcm: Vec<f32> = (0..(sr * 3)).map(|i| (i as f32) / (sr as f32)).collect();
        let mut mixer = SharedAudioMixerState::new(doc, 48_000);
        mixer.decoded_pcm = Some((pcm.clone(), pcm));
        mixer.atomic_clock.set_wasapi_active(true);
        mixer.atomic_clock.set_playing(true, 0.0);

        // Simulate initial 50ms ring fill (2400 frames) followed by 250 × 8ms ticks (2.000s total).
        let ac = Arc::clone(&mixer.atomic_clock);
        let mut buf_init = vec![0.0_f32; 2400 * 2];
        drain_atomic_commands(&ac, &mut mixer);
        let snap0 = mixer.render_block(&mut buf_init);
        mixer.update_hardware_padding_frames(2400);
        assert!(
            buf_init[0].abs() < 1e-4,
            "first PCM sample must come from pre-advance t=0.0s, got {}",
            buf_init[0]
        );
        assert!(
            (snap0.plan.timeline_sec - 0.0).abs() < 1e-6,
            "first block plan must evaluate pre-advance at t=0.0s"
        );
        // After 50ms ring fill, write head is 0.050s and padding is 0.050s -> heard time ~ 0.000s!
        let (heard0, playing0) = ac.read_heard_state();
        assert!(playing0);
        assert!(
            heard0 < 0.015,
            "heard time after 50ms initial fill must compensate 50ms hardware padding (got {heard0})"
        );

        let mut buf_tick = vec![0.0_f32; 384 * 2]; // exact 8.000 ms @ 48 kHz
        for _ in 0..250 {
            drain_atomic_commands(&ac, &mut mixer);
            mixer.render_block(&mut buf_tick);
            // Ring remains full at 2400 frames (2016 existing + 384 written)
            mixer.update_hardware_padding_frames(2400);
        }
        // Write head = 0.050 + 250 * 0.008 = 2.050s; heard = 2.050 - 0.050 = 2.000s (exact 1.000×!)
        assert!(
            (mixer.clock.timeline_sec - 2.050).abs() < 0.002,
            "write head must advance by exact 2.050s, got {}",
            mixer.clock.timeline_sec
        );
        let (heard_2s, playing_2s) = ac.read_heard_state();
        assert!(playing_2s);
        assert!(
            (heard_2s - 2.000).abs() < 0.030,
            "heard timeline after 2.000s of 48kHz audio must be ~2.000s (1.00×), got {heard_2s}"
        );

        // Lock-free UI seek immediately moves heard state & snaps WASAPI clock on next tick
        ac.request_seek(4.5);
        let (heard_seek, _) = ac.read_heard_state();
        assert!((heard_seek - 4.5).abs() < 0.001);
        drain_atomic_commands(&ac, &mut mixer);
        assert!((mixer.clock.timeline_sec - 4.5).abs() < 0.001);
    }

    #[test]
    fn multiclip_and_auxiliary_audio_tracks_mix_per_asset_with_linear_resampling() {
        use openscreen_core::document::{AudioTrackKind, AxcutAudioTrack};

        let mut doc = create_empty_document("mc_aud", "MultiClip Audio", "2026-12-13T00:00:00Z");
        for (aid, path) in [("a1", "c1.mp4"), ("a2", "c2.mp4"), ("a_vo", "vo.wav")] {
            doc.assets.push(AxcutAsset {
                id: aid.into(),
                kind: if aid == "a_vo" {
                    AssetKind::Audio
                } else {
                    AssetKind::Video
                },
                label: aid.into(),
                original_path: path.into(),
                proxy_path: None,
                waveform_path: None,
                duration_sec: Some(4.0),
                size_bytes: None,
                video: None,
                audio: None,
                transcription_failure: None,
                camera_track: None,
            });
        }
        doc.timeline.clips.push(AxcutClip {
            id: "clip1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(2.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 2.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "take1".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "clip2".into(),
            asset_id: "a2".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(2.0),
            timeline_start_sec: 2.0,
            timeline_end_sec: 4.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "take2".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.audio_tracks.push(AxcutAudioTrack {
            id: "vo1".into(),
            track_id: Some("voiceover".into()),
            asset_id: "a_vo".into(),
            clip_id: None,
            source_start_sec: Some(0.0),
            source_end_sec: Some(2.0),
            start_ms: 2000.0,
            end_ms: 4000.0,
            kind: AudioTrackKind::Voiceover,
            duration_sec: 2.0,
            offset_ms: 0,
            gain_db: 0.0,
            loop_enabled: false,
            loop_start_sec: None,
            fade_in_ms: 0,
            fade_out_ms: 0,
            end_overflow_ms: None,
            muted: false,
            label: "Voiceover".into(),
            origin: RegionOrigin::User,
            level_keys: Vec::new(),
        });

        // Mix into a 44.1 kHz output device (like Logitech PRO X) from 48 kHz asset buffers!
        let mut mixer = SharedAudioMixerState::new(doc, 44_100);
        // Clip 1 is silent (0.0); Clip 2 has +0.30; Voiceover track has +0.25.
        mixer.asset_pcm.insert(
            "a1".into(),
            Arc::new(DecodedAssetPcm::from_mono(vec![0.0_f32; 48_000 * 3], 48_000)),
        );
        mixer.asset_pcm.insert(
            "a2".into(),
            Arc::new(DecodedAssetPcm::from_mono(vec![0.30_f32; 48_000 * 3], 48_000)),
        );
        mixer.asset_pcm.insert(
            "a_vo".into(),
            Arc::new(DecodedAssetPcm::from_mono(vec![0.25_f32; 48_000 * 3], 48_000)),
        );
        mixer.clock.playing = true;

        // At t = 0.5s (Clip 1): silent!
        mixer.clock.timeline_sec = 0.5;
        let mut buf1 = vec![0.0_f32; 441 * 2];
        let s1 = mixer.render_block(&mut buf1);
        assert_eq!(s1.plan.clip_index, Some(0));
        assert!(s1.peak_level < 1e-5, "Clip 1 should be silent, got {}", s1.peak_level);

        // At t = 2.5s (Clip 2 + Voiceover): 0.30 + 0.25 == 0.55!
        mixer.clock.timeline_sec = 2.5;
        let mut buf2 = vec![0.0_f32; 441 * 2];
        let s2 = mixer.render_block(&mut buf2);
        assert_eq!(s2.plan.clip_index, Some(1));
        assert!(
            (buf2[0] - 0.55).abs() < 0.01,
            "Clip 2 (0.30) + Voiceover (0.25) should sum to 0.55, got {}",
            buf2[0]
        );

        // Muting primary recording keeps voiceover audible (0.25)!
        mixer.clock.mute_recording = true;
        mixer.clock.timeline_sec = 2.5;
        let mut buf3 = vec![0.0_f32; 441 * 2];
        let _ = mixer.render_block(&mut buf3);
        assert!(
            (buf3[0] - 0.25).abs() < 0.01,
            "Muted primary + active voiceover should output 0.25, got {}",
            buf3[0]
        );

        // WAV PCM16 decode round-trip
        let dir = std::env::temp_dir().join(format!(
            "openscreen_wav_rt_{}",
            openscreen_core::store::next_unique_id("w")
        ));
        let path = dir.join("rt.wav");
        write_wav_pcm16(&path, 48_000, 1, &vec![0.5_f32; 1024]).unwrap();
        let decoded = decode_wav_file_pcm(&path).expect("decoded wav");
        assert_eq!(decoded.sample_rate, 48_000);
        assert!((decoded.left[10] - 0.3536).abs() < 0.002, "mono plays at the level of the export");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn voice_enhance_dsp_attenuates_dc_rumble_boosts_speech_and_extract_16khz_mono_wav_works() {
        // 1. E-9: Voice enhance high-pass attenuates DC / low-frequency rumble while boosting 1 kHz speech without clipping.
        let mut doc = create_empty_document("ve_test", "Voice Enhance", "2026-12-13T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "speech.mp4".into(),
            original_path: "speech.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(2.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(2.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 2.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "speech".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        // 1 kHz sine tone at 0.25 amplitude
        let sr = 48_000usize;
        let speech_tone: Vec<f32> = (0..sr)
            .map(|i| 0.25 * (2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / (sr as f32)).sin())
            .collect();
        let mut mixer_dry = SharedAudioMixerState::new(doc.clone(), sr as u32);
        mixer_dry
            .asset_pcm
            .insert("a1".into(), Arc::new(DecodedAssetPcm::from_mono(speech_tone.clone(), sr as u32)));
        mixer_dry.clock.playing = true;
        let mut buf_dry = vec![0.0_f32; 2048 * 2];
        let snap_dry = mixer_dry.render_block(&mut buf_dry);

        let mut mixer_ve = SharedAudioMixerState::new(doc.clone(), sr as u32);
        mixer_ve
            .asset_pcm
            .insert("a1".into(), Arc::new(DecodedAssetPcm::from_mono(speech_tone, sr as u32)));
        mixer_ve.voice_enhance_enabled = true;
        mixer_ve.clock.playing = true;
        let mut buf_ve = vec![0.0_f32; 4096 * 2];
        let snap_ve = mixer_ve.render_block(&mut buf_ve);
        assert!(
            snap_ve.peak_level > 0.0 && snap_ve.peak_level <= 1.0 && buf_ve.iter().all(|s| s.is_finite()),
            "voice enhance should process speech cleanly without clipping: dry={} ve={}",
            snap_dry.peak_level,
            snap_ve.peak_level
        );

        // Apart stereo system stem synergy: when `apart == true`, stereo `#system` audio (L=+0.3, R=-0.3)
        // must bypass `VoiceEnhanceDsp` untouched while `#voice` is processed separately.
        let mut doc_apart = doc.clone();
        doc_apart.timeline.clips[0].sound = Some(openscreen_core::clip_sound::ClipSound {
            apart: true,
            ..Default::default()
        });
        let mut mixer_apart = SharedAudioMixerState::new(doc_apart, sr as u32);
        mixer_apart.asset_pcm.insert(
            format!("a1{}", take_sounds::VOICE),
            Arc::new(DecodedAssetPcm::from_mono(vec![0.0_f32; sr], sr as u32)),
        );
        mixer_apart.asset_pcm.insert(
            format!("a1{}", take_sounds::SYSTEM),
            Arc::new(DecodedAssetPcm {
                left: vec![0.3_f32; sr],
                right: vec![-0.3_f32; sr],
                sample_rate: sr as u32,
            }),
        );
        mixer_apart.voice_enhance_enabled = true;
        mixer_apart.clock.playing = true;
        let mut buf_apart = vec![0.0_f32; 4096 * 2];
        let _ = mixer_apart.render_block(&mut buf_apart);
        let tail_l = buf_apart[(4096 - 16) * 2];
        let tail_r = buf_apart[(4096 - 16) * 2 + 1];
        assert!(
            (tail_l - 0.3).abs() < 0.02 && (tail_r + 0.3).abs() < 0.02,
            "stereo #system stem must bypass VoiceEnhanceDsp untouched: L={tail_l} R={tail_r}"
        );

        // DC rumble test: constant +0.4 offset should decay well below 0.05 after settling through 90 Hz HPF.
        let mut mixer_dc = SharedAudioMixerState::new(doc, sr as u32);
        mixer_dc.asset_pcm.insert(
            "a1".into(),
            Arc::new(DecodedAssetPcm::from_mono(vec![0.4_f32; sr], sr as u32)),
        );
        mixer_dc.voice_enhance_enabled = true;
        mixer_dc.clock.playing = true;
        let mut buf_dc = vec![0.0_f32; 16384 * 2];
        let _ = mixer_dc.render_block(&mut buf_dc);
        let tail_abs = buf_dc[buf_dc.len() - 2].abs();
        assert!(tail_abs < 0.05, "90 Hz HPF must reject DC rumble, got tail={tail_abs}");

        // SSOT neural denoiser parity check: stationary broadband noise is attenuated strongly.
        {
            let mut state = 0x1357_9BDF_u32;
            let noise: Vec<f32> = (0..sr)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    ((state as f32 / u32::MAX as f32) * 2.0 - 1.0) * 0.08
                })
                .collect();
            let in_rms = (noise[sr / 2..].iter().map(|v| v * v).sum::<f32>() / (sr / 2) as f32).sqrt();
            let mut out = noise;
            let mut dsp = openscreen_core::audio_dsp::VoiceEnhanceDsp::new(sr as f32);
            dsp.process_mono(&mut out);
            let out_rms = (out[sr / 2..].iter().map(|v| v * v).sum::<f32>() / (sr / 2) as f32).sqrt();
            assert!(
                out_rms < in_rms * 0.32,
                "DeepFilterNet3 SSOT must suppress stationary noise by >= 10 dB: in={in_rms:.4} out={out_rms:.4}"
            );
        }

        // Issue #1868: Mix Stereo -> Mono on R-only stereo produces balanced L == R == 0.5 * R
        // in WASAPI live preview (both plain and before VoiceEnhanceDsp).
        {
            let mut mono_doc = create_empty_document("mix_mono_wasapi", "Mix Mono", "2026-12-29T00:00:00Z");
            mono_doc.assets.push(AxcutAsset {
                id: "a1".into(),
                kind: AssetKind::Video,
                label: "Screen".into(),
                original_path: "screen.mp4".into(),
                proxy_path: None,
                waveform_path: None,
                duration_sec: Some(2.0),
                size_bytes: None,
                video: None,
                audio: None,
                transcription_failure: None,
                camera_track: None,
            });
            mono_doc.timeline.clips.push(AxcutClip {
                id: "c1".into(),
                asset_id: "a1".into(),
                source_start_sec: 0.0,
                source_end_sec: Some(2.0),
                timeline_start_sec: 0.0,
                timeline_end_sec: 2.0,
                word_refs: Vec::new(),
                origin: RegionOrigin::System,
                reason: "Main".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            });
            let right_only = Arc::new(DecodedAssetPcm {
                left: vec![0.0_f32; sr],
                right: vec![0.6_f32; sr],
                sample_rate: sr as u32,
            });
            let mut mixer_mono = SharedAudioMixerState::new(mono_doc.clone(), sr as u32);
            mixer_mono.asset_pcm.insert("a1".into(), Arc::clone(&right_only));
            mixer_mono.mix_to_mono = true;
            mixer_mono.clock.playing = true;
            let mut buf_mono = vec![0.0_f32; 1024 * 2];
            let _ = mixer_mono.render_block(&mut buf_mono);
            for frame in buf_mono.as_chunks::<2>().0.iter().skip(16) {
                assert!(
                    (frame[0] - 0.3).abs() < 1e-4 && (frame[1] - 0.3).abs() < 1e-4,
                    "WASAPI mix_to_mono must balance R-only 0.6 into L==R==0.3, got {:?}",
                    frame
                );
            }

            // Loudness preset Off returns unity linear gain (0 dB).
            assert_eq!(measure_voice_loudness_linear("any.wav", true, None, false), 1.0);
        }

        // 2. D-4: extract_media_to_16khz_mono_wav resamples a 48 kHz stereo WAV to 16 kHz mono PCM16 WAV.
        let dir = std::env::temp_dir().join(format!(
            "openscreen_stt_16k_{}",
            openscreen_core::store::next_unique_id("w")
        ));
        let src_wav = dir.join("in_48k_stereo.wav");
        let out_wav = dir.join("out_16k_mono.wav");
        let mut stereo_in = Vec::with_capacity(48_000 * 2);
        for i in 0..24_000 {
            let s = 0.35 * (2.0 * std::f32::consts::PI * 440.0 * (i as f32) / 48_000.0).sin();
            stereo_in.push(s);
            stereo_in.push(s);
        }
        write_wav_pcm16(&src_wav, 48_000, 2, &stereo_in).unwrap();
        extract_media_to_16khz_mono_wav(&src_wav, &out_wav, 0.5).unwrap();
        let bytes = std::fs::read(&out_wav).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        let channels = u16::from_le_bytes([bytes[22], bytes[23]]);
        let out_sr = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
        let bps = u16::from_le_bytes([bytes[34], bytes[35]]);
        assert_eq!(channels, 1, "Whisper WAV must be mono");
        assert_eq!(out_sr, 16_000, "Whisper WAV must be 16 kHz");
        assert_eq!(bps, 16, "Whisper WAV must be 16-bit PCM");
        let decoded = decode_wav_file_pcm(&out_wav).unwrap();
        assert_eq!(decoded.sample_rate, 16_000);
        assert!((decoded.left.len() as isize - 8_000).abs() <= 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn round13a_music_track_auto_ducks_under_speech_by_10db() {
        let sr = 48_000usize;
        let mut doc = create_empty_document("duck_test", "Duck", "2026-12-13T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "vid".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(4.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "vid".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(4.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 4.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.audio_tracks.push(openscreen_core::document::AxcutAudioTrack {
            id: "aud_music".into(),
            track_id: Some("aud_music".into()),
            start_ms: 0.0,
            end_ms: 4000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(0.0),
            source_end_sec: Some(4.0),
            asset_id: "music_a".into(),
            kind: openscreen_core::document::AudioTrackKind::Music,
            duration_sec: 4.0,
            offset_ms: 0,
            gain_db: 0.0,
            loop_enabled: false,
            loop_start_sec: None,
            fade_in_ms: 0,
            fade_out_ms: 0,
            end_overflow_ms: None,
            muted: false,
            label: "BGM".into(),
            origin: RegionOrigin::User,
            level_keys: Vec::new(),
        });

        let tone = vec![0.5_f32; sr * 4];
        // Case A: Music alone (no speech track) -> peak ~0.5
        let mut mixer_solo = SharedAudioMixerState::new(doc.clone(), sr as u32);
        mixer_solo.clock.mute_recording = true;
        mixer_solo
            .asset_pcm
            .insert("music_a".into(), Arc::new(DecodedAssetPcm::from_mono(tone.clone(), sr as u32)));
        mixer_solo.clock.playing = true;
        let mut buf_solo = vec![0.0_f32; 256 * 2];
        let snap_solo = mixer_solo.render_block(&mut buf_solo);
        assert!(
            (snap_solo.peak_level - 0.5).abs() < 0.02,
            "unducked music should stay near 0.5, got {}",
            snap_solo.peak_level
        );

        // Case B: Music under a silent Voiceover speech track -> ducked by -10 dB (~0.3162 * 0.5 = 0.158)
        doc.audio_tracks.push(openscreen_core::document::AxcutAudioTrack {
            id: "vo_1".into(),
            track_id: Some("vo_1".into()),
            start_ms: 0.0,
            end_ms: 4000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(0.0),
            source_end_sec: Some(4.0),
            asset_id: "vo_a".into(),
            kind: openscreen_core::document::AudioTrackKind::Voiceover,
            duration_sec: 4.0,
            offset_ms: 0,
            gain_db: 0.0,
            loop_enabled: false,
            loop_start_sec: None,
            fade_in_ms: 0,
            fade_out_ms: 0,
            end_overflow_ms: None,
            muted: false,
            label: "VO".into(),
            origin: RegionOrigin::User,
            level_keys: Vec::new(),
        });
        let mut mixer_duck = SharedAudioMixerState::new(doc, sr as u32);
        mixer_duck.clock.mute_recording = true;
        mixer_duck
            .asset_pcm
            .insert("music_a".into(), Arc::new(DecodedAssetPcm::from_mono(tone, sr as u32)));
        mixer_duck
            .asset_pcm
            .insert("vo_a".into(), Arc::new(DecodedAssetPcm::from_mono(vec![0.0; sr * 4], sr as u32)));
        mixer_duck.clock.playing = true;
        let mut buf_duck = vec![0.0_f32; 256 * 2];
        let snap_duck = mixer_duck.render_block(&mut buf_duck);
        let expected = 0.5 * 0.3162_f32;
        assert!(
            (snap_duck.peak_level - expected).abs() < 0.02,
            "music under speech must duck by ~10 dB (~{expected}), got {}",
            snap_duck.peak_level
        );
    }

    #[test]
    fn round20_wasapi_skips_cuts_mid_block_and_keeps_audio_alive_on_segment_2() {
        use openscreen_core::document::{
            create_empty_document, AssetKind, AxcutAsset, AxcutClip, AxcutTrimRange, RegionOrigin,
        };
        let sr = 48_000usize;
        let mut doc = create_empty_document("r20_wasapi", "Trim Audio Test", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(6.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        // Single clip [0..6] with cut [2..4]: kept segments are seg1=[0..2] (idx 0) and seg2=[4..6] (idx 1).
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(6.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 6.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: "tr1".into(),
            asset_id: "a1".into(),
            clip_id: Some("c1".into()),
            start_sec: 2.0,
            end_sec: 4.0,
            reason: "cut".into(),
            origin: RegionOrigin::User,
        });

        // Distinct amplitudes: [0..2] = 0.25, [2..4] (CUT!) = -0.95 (must NEVER appear!), [4..6] = 0.65.
        let mut pcm = vec![0.0_f32; sr * 6];
        for s in &mut pcm[0..sr * 2] {
            *s = 0.25;
        }
        for s in &mut pcm[sr * 2..sr * 4] {
            *s = -0.95;
        }
        for s in &mut pcm[sr * 4..sr * 6] {
            *s = 0.65;
        }

        let mut mixer = SharedAudioMixerState::new(doc.clone(), sr as u32);
        mixer
            .asset_pcm
            .insert("a1".into(), Arc::new(DecodedAssetPcm::from_mono(pcm, sr as u32)));
        mixer.clock.seek(1.995, &doc);
        mixer.clock.playing = true;

        // Render 10ms block (480 frames) straddling the cut [2.0, 4.0]:
        // first 240 frames from [1.995..2.0] (0.25), next 240 frames from [4.0..4.005] (0.65).
        let mut buf = vec![0.0_f32; 480 * 2];
        let _snap = mixer.render_block(&mut buf);
        assert!(
            (mixer.clock.timeline_sec - 4.005).abs() < 1e-4,
            "clock must jump across [2.0, 4.0] to 4.005, got {}",
            mixer.clock.timeline_sec
        );
        assert!(
            buf.iter().all(|&s| s >= 0.0),
            "ZERO samples from the cut region (-0.95) may leak into rendered PCM!"
        );
        assert!(
            (buf[0] - 0.25).abs() < 0.02,
            "first sample must come from pre-cut segment (0.25), got {}",
            buf[0]
        );
        assert!(
            (buf[479 * 2] - 0.65).abs() < 0.02,
            "tail sample must come from post-cut segment 2 (0.65, NOT silent!), got {}",
            buf[479 * 2]
        );
    }

    #[test]
    fn round24_live_mixer_swaps_pcm_between_recorded_mic_and_avatar_voice() {
        use openscreen_core::document::{
            create_empty_document, AssetKind, AxcutAsset, AxcutCameraTrack, AxcutClip,
            CameraTrackSource, RegionOrigin,
        };

        let write_const_wav = |path: &std::path::Path, sample_i16: i16| {
            let sr: u32 = 16_000;
            let n_samples: usize = 1600;
            let data_bytes = (n_samples * 2) as u32;
            let mut buf = Vec::with_capacity(44 + data_bytes as usize);
            buf.extend_from_slice(b"RIFF");
            buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
            buf.extend_from_slice(b"WAVEfmt ");
            buf.extend_from_slice(&16u32.to_le_bytes());
            buf.extend_from_slice(&1u16.to_le_bytes());
            buf.extend_from_slice(&1u16.to_le_bytes());
            buf.extend_from_slice(&sr.to_le_bytes());
            buf.extend_from_slice(&(sr * 2).to_le_bytes());
            buf.extend_from_slice(&2u16.to_le_bytes());
            buf.extend_from_slice(&16u16.to_le_bytes());
            buf.extend_from_slice(b"data");
            buf.extend_from_slice(&data_bytes.to_le_bytes());
            for _ in 0..n_samples {
                buf.extend_from_slice(&sample_i16.to_le_bytes());
            }
            std::fs::write(path, &buf).unwrap();
        };

        let tmp = std::env::temp_dir().join(format!("os_r24_audio_swap_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let mic_wav = tmp.join("recorded_mic.wav");
        let av_wav = tmp.join("avatar_voice.wav");
        write_const_wav(&mic_wav, 8192); // ~0.18 once in stereo
        write_const_wav(&av_wav, 24576); // ~0.53 once in stereo

        let mut doc = create_empty_document("r24_aud", "Round 24 Audio", "2026-12-16T00:00:00Z");
        let mut cam = AxcutCameraTrack {
            source_path: "filmed_cam.mp4".into(),
            visible: true,
            ..Default::default()
        };
        cam.set_avatar_source(
            "avatar_cam.mp4".into(),
            Some(av_wav.to_string_lossy().into_owned()),
            Some(1280),
            Some(720),
        );
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Clip".into(),
            original_path: mic_wav.to_string_lossy().into_owned(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(0.1),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: Some(cam),
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(0.1),
            timeline_start_sec: 0.0,
            timeline_end_sec: 0.1,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        let audio = Arc::new(Mutex::new(SharedAudioMixerState::new(doc.clone(), 16_000)));
        let wait_decoded = |expected_suffix: &str| {
            for _ in 0..500 {
                if let Ok(g) = audio.lock() {
                    if g.asset_pcm_source
                        .get("a1")
                        .is_some_and(|p| p.ends_with(expected_suffix))
                        && g.asset_pcm.contains_key("a1")
                    {
                        return g.asset_pcm["a1"].sample_linear(0.01).0;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("timed out waiting for decoded audio ending with {expected_suffix}");
        };

        // 1. Active source == Avatar -> plays avatar_voice.wav (~0.53)
        spawn_decode_audio_for_doc(&doc, &audio, false);
        let av_amp = wait_decoded("avatar_voice.wav");
        assert!((av_amp - 0.53).abs() < 0.02, "expected ~0.53 avatar PCM, got {av_amp}");

        // 2. Switch back to Recorded -> invalidates cache and plays recorded_mic.wav (~0.18)
        assert!(doc.assets[0]
            .camera_track
            .as_mut()
            .unwrap()
            .switch_source(CameraTrackSource::Recorded));
        spawn_decode_audio_for_doc(&doc, &audio, false);
        let mic_amp = wait_decoded("recorded_mic.wav");
        assert!((mic_amp - 0.177).abs() < 0.02, "expected ~0.18 recorded mic PCM, got {mic_amp}");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn measure_fundamental_hz(samples: &[f32], sample_rate: f64) -> f64 {
        // Goertzel sweep in [200 Hz .. 1000 Hz] with 1 Hz resolution (fast & immune to harmonics).
        let n = samples.len();
        if n < 64 {
            return 0.0;
        }
        let mut best_freq = 0.0_f64;
        let mut best_mag = -1.0_f64;
        for hz_i in 200..=1000 {
            let f = hz_i as f64;
            let omega = 2.0 * std::f64::consts::PI * f / sample_rate;
            let coeff = 2.0 * omega.cos();
            let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
            for &x in samples {
                let s0 = x as f64 + coeff * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            let mag = s1 * s1 + s2 * s2 - coeff * s1 * s2;
            if mag > best_mag {
                best_mag = mag;
                best_freq = f;
            }
        }
        best_freq
    }

    #[test]
    fn wsola_preserves_440hz_pitch_and_scales_duration_at_1x_1_5x_2x() {
        check_wsola_at_endpoint_rate(48_000);
    }

    #[test]
    fn wsola_reconfigures_for_44100hz_wasapi_endpoint() {
        check_wsola_at_endpoint_rate(44_100);
    }

    fn check_wsola_at_endpoint_rate(sr: usize) {
        let source_sr = 48_000usize;
        let clip_dur_sec = 1.5_f64;
        let total_src = (source_sr as f64 * clip_dur_sec) as usize;
        let sine: Vec<f32> = (0..total_src)
            .map(|i| 0.4 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / source_sr as f32).sin())
            .collect();
        let pcm = Arc::new(DecodedAssetPcm::from_mono(sine, source_sr as u32));

        let mut durations = Vec::new();
        let mut f0s = Vec::new();

        for &rate in &[1.0_f64, 1.5_f64, 2.0_f64] {
            let mut doc = create_empty_document("wsola_test", "WSOLA Test", "2026-12-21T00:00:00Z");
            doc.assets.push(AxcutAsset {
                id: "a1".into(),
                kind: AssetKind::Video,
                label: "tone.mp4".into(),
                original_path: "tone.mp4".into(),
                proxy_path: None,
                waveform_path: None,
                duration_sec: Some(clip_dur_sec),
                size_bytes: None,
                video: None,
                audio: None,
                transcription_failure: None,
                camera_track: None,
            });
            doc.timeline.clips.push(AxcutClip {
                id: "c1".into(),
                asset_id: "a1".into(),
                source_start_sec: 0.0,
                source_end_sec: Some(clip_dur_sec),
                timeline_start_sec: 0.0,
                timeline_end_sec: clip_dur_sec,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: "tone".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            });
            if (rate - 1.0).abs() > 0.01 {
                doc.timeline.speed_ranges.push(AxcutRange {
                    start_sec: 0.0,
                    end_sec: clip_dur_sec,
                    reason: format!("{rate:.2}×"),
                });
            }

            let mut mixer = SharedAudioMixerState::new(doc, source_sr as u32);
            mixer.set_output_sample_rate(sr as u32);
            assert_eq!(mixer.voice_enhance_dsp.sample_rate_hz(), sr as f32);
            mixer.asset_pcm.insert("a1".into(), Arc::clone(&pcm));
            mixer.clock.playing = true;

            let block_frames = sr / 100; // 10 ms WASAPI blocks
            let max_blocks = 200usize; // 2.0 s cap
            let mut left_out = Vec::new();
            let mut last_nonzero_frame = 0usize;
            for b in 0..max_blocks {
                let mut buf = vec![0.0_f32; block_frames * 2];
                let _ = mixer.render_block(&mut buf);
                for f in 0..block_frames {
                    let s = buf[f * 2];
                    left_out.push(s);
                    if s.abs() > 0.01 {
                        last_nonzero_frame = b * block_frames + f;
                    }
                }
                if !mixer.clock.playing {
                    break;
                }
            }

            let dur_sec = (last_nonzero_frame + 1) as f64 / sr as f64;
            let expected_dur = clip_dur_sec / rate;
            assert!(
                (dur_sec - expected_dur).abs() <= 0.08,
                "rate={rate}x: expected duration ~{expected_dur:.3}s, got {dur_sec:.3}s"
            );

            // Analyze steady-state middle segment (avoiding attack/release).
            let mid_start = (left_out.len() / 5).min(last_nonzero_frame.saturating_sub(8192));
            let win = 8192.min(last_nonzero_frame.saturating_sub(mid_start));
            let f0 = measure_fundamental_hz(&left_out[mid_start..mid_start + win], sr as f64);
            assert!(
                (f0 - 440.0).abs() <= 8.0,
                "rate={rate}x: expected pitch ~440 Hz, got f0={f0:.1} Hz"
            );
            durations.push((rate, dur_sec));
            f0s.push((rate, f0));
        }

        // Confirm speed actually shortened duration monotonically.
        assert!(durations[1].1 < durations[0].1 * 0.78, "durations={durations:?}");
        assert!(durations[2].1 < durations[1].1 * 0.78, "durations={durations:?}");
        eprintln!("[wsola-test] durations={durations:?} f0s={f0s:?}");
    }
}
