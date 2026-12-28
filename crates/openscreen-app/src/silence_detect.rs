//! Pure-Rust audio silence scanner for `AxcutDocument` (`#1721`).
//!
//! Streams decoded clip audio through [`openscreen_core::silence_detect::SilenceDetector`]
//! without requiring a Whisper transcript, so Auto-enhance -> "Cut silences (from audio)"
//! works identically across Windows, macOS, and Linux.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use openscreen_core::document::{AssetKind, AxcutDocument};
use openscreen_core::silence_detect::{
    silence_cuts_for_document, total_cut_seconds, AudioSilenceCut, DetectedSilences,
    SilenceDetector,
};
use serde::{Deserialize, Serialize};

/// Result returned by [`detect_document_audio_silences`] for UI feedback and `ApplyAudioSilenceCuts`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSilenceScanResult {
    pub cuts: Vec<AudioSilenceCut>,
    pub total_cut_sec: f64,
    pub scanned_assets: usize,
    pub audio_assets_found: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_reason: Option<String>,
}

/// Detect uncut silent pauses across all video/audio clips on `doc.timeline` purely from audio.
///
/// Decodes one 60-second chunk at a time so multi-hour recordings stay bounded in memory.
pub fn detect_document_audio_silences(doc: &AxcutDocument) -> AudioSilenceScanResult {
    if doc.timeline.clips.is_empty() {
        return AudioSilenceScanResult {
            skipped_reason: Some("no_clips".to_owned()),
            ..AudioSilenceScanResult::default()
        };
    }

    let mut unique_asset_ids = HashSet::new();
    let mut ordered_asset_ids = Vec::new();
    for clip in &doc.timeline.clips {
        if unique_asset_ids.insert(clip.asset_id.clone()) {
            ordered_asset_ids.push(clip.asset_id.clone());
        }
    }

    let mut silences_by_asset: HashMap<String, DetectedSilences> = HashMap::new();
    let mut scanned_assets = 0usize;
    let mut audio_assets_found = 0usize;

    for asset_id in &ordered_asset_ids {
        let Some(asset) = doc.assets.iter().find(|a| &a.id == asset_id) else {
            continue;
        };
        if !matches!(asset.kind, AssetKind::Video | AssetKind::Audio) {
            continue;
        }
        scanned_assets += 1;

        let raw_path =
            crate::settings_store::resolve_bundled_asset_path(asset.effective_audio_source_path());
        // If a take keeps voice and system audio separate, inspect the speaker voice stem first.
        let candidate_path = match crate::take_sounds::apart(Path::new(&raw_path)) {
            Some([Some(voice), _]) if voice.is_file() => voice.to_string_lossy().into_owned(),
            _ => raw_path,
        };
        if !Path::new(&candidate_path).is_file() {
            continue;
        }

        let max_end_sec = doc
            .timeline
            .clips
            .iter()
            .filter(|c| c.asset_id == asset.id)
            .map(|c| c.resolved_source_end_sec())
            .fold(0.0_f64, f64::max);
        let hint_duration = asset
            .duration_sec
            .filter(|d| d.is_finite() && *d > 0.0)
            .or_else(|| (max_end_sec > 0.0).then_some(max_end_sec));

        if let Some(detected) = scan_file_for_silences(&candidate_path, hint_duration) {
            audio_assets_found += 1;
            silences_by_asset.insert(asset.id.clone(), detected);
        }
    }

    if audio_assets_found == 0 {
        return AudioSilenceScanResult {
            cuts: Vec::new(),
            total_cut_sec: 0.0,
            scanned_assets,
            audio_assets_found: 0,
            skipped_reason: Some("no_audio".to_owned()),
        };
    }

    let cuts = silence_cuts_for_document(doc, &silences_by_asset);
    let total_cut_sec = total_cut_seconds(&cuts);
    let skipped_reason = cuts.is_empty().then(|| "no_silences".to_owned());

    AudioSilenceScanResult {
        cuts,
        total_cut_sec,
        scanned_assets,
        audio_assets_found,
        skipped_reason,
    }
}

/// Scan a single media file for silent stretches, streaming 60 seconds at a time.
pub fn scan_file_for_silences(path: &str, duration_hint: Option<f64>) -> Option<DetectedSilences> {
    if let Some(wav) = scan_wav_file(Path::new(path)) {
        return Some(wav);
    }
    scan_with_compositor_decoder(path, duration_hint)
}

#[cfg(feature = "compositor-bridge")]
fn scan_with_compositor_decoder(
    path: &str,
    duration_hint: Option<f64>,
) -> Option<DetectedSilences> {
    use openscreen_compositor::audio::{decode_clip_audio, AUDIO_OUTPUT_SAMPLE_RATE};

    const CHUNK_SEC: f64 = 60.0;
    const MAX_SCAN_SEC: f64 = 4.0 * 3600.0;

    let end = duration_hint
        .filter(|d| d.is_finite() && *d > 0.0)
        .unwrap_or(CHUNK_SEC)
        .min(MAX_SCAN_SEC);
    let mut detector = SilenceDetector::new(AUDIO_OUTPUT_SAMPLE_RATE as u32);
    let mut start = 0.0_f64;
    let mut decoded_any = false;

    while start < end {
        let stop = (start + CHUNK_SEC).min(end);
        let Ok(Some(pcm)) = decode_clip_audio(path, start, stop) else {
            break;
        };
        let frames = pcm.iter().map(Vec::len).max().unwrap_or(0);
        if frames == 0 {
            break;
        }
        decoded_any = true;
        detector.push_planar(&pcm);
        start = stop;
    }

    if !decoded_any {
        return None;
    }
    Some(detector.finish())
}

#[cfg(not(feature = "compositor-bridge"))]
fn scan_with_compositor_decoder(_path: &str, _duration_hint: Option<f64>) -> Option<DetectedSilences> {
    None
}

/// Pure-Rust streaming PCM16 / IEEE-float32 RIFF WAV reader (fast path for `.wav` files and
/// zero-FFmpeg fallback in unit tests).
fn scan_wav_file(path: &Path) -> Option<DetectedSilences> {
    let ext = path.extension()?.to_str()?;
    if !ext.eq_ignore_ascii_case("wav") {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let mut riff = [0u8; 12];
    reader.read_exact(&mut riff).ok()?;
    if &riff[0..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
        return None;
    }

    let mut audio_format = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;

    loop {
        let mut hdr = [0u8; 8];
        if reader.read_exact(&mut hdr).is_err() {
            return None;
        }
        let chunk_id = &hdr[0..4];
        let chunk_size = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
        if chunk_id == b"fmt " {
            let mut fmt = vec![0u8; chunk_size];
            reader.read_exact(&mut fmt).ok()?;
            if fmt.len() < 16 {
                return None;
            }
            audio_format = u16::from_le_bytes([fmt[0], fmt[1]]);
            channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
            bits_per_sample = u16::from_le_bytes([fmt[14], fmt[15]]);
            if chunk_size % 2 == 1 {
                let mut pad = [0u8; 1];
                let _ = reader.read_exact(&mut pad);
            }
        } else if chunk_id == b"data" {
            if channels == 0 || sample_rate == 0 {
                return None;
            }
            let bytes_per_sample = match (audio_format, bits_per_sample) {
                (1, 16) => 2usize,
                (3, 32) => 4usize,
                _ => return None,
            };
            let frame_bytes = bytes_per_sample * (channels as usize);
            if frame_bytes == 0 {
                return None;
            }
            let mut detector = SilenceDetector::new(sample_rate);
            let mut remaining = chunk_size;
            let chunk_frames = 16_384usize;
            let mut buf = vec![0u8; chunk_frames * frame_bytes];
            let mut mono = Vec::with_capacity(chunk_frames);
            let ch_count = channels as f32;

            while remaining >= frame_bytes {
                let to_read = remaining.min(buf.len()) / frame_bytes * frame_bytes;
                if to_read == 0 {
                    break;
                }
                if reader.read_exact(&mut buf[..to_read]).is_err() {
                    break;
                }
                remaining -= to_read;
                mono.clear();
                for frame in buf[..to_read].chunks_exact(frame_bytes) {
                    let mut sum = 0.0_f32;
                    for ch in 0..(channels as usize) {
                        let off = ch * bytes_per_sample;
                        let s = if audio_format == 1 {
                            i16::from_le_bytes([frame[off], frame[off + 1]]) as f32 / 32_768.0
                        } else {
                            f32::from_le_bytes([
                                frame[off],
                                frame[off + 1],
                                frame[off + 2],
                                frame[off + 3],
                            ])
                        };
                        sum += s;
                    }
                    mono.push(sum / ch_count);
                }
                detector.push_mono(&mono);
            }
            return Some(detector.finish());
        } else {
            let skip = chunk_size + (chunk_size % 2);
            std::io::copy(&mut reader.by_ref().take(skip as u64), &mut std::io::sink()).ok()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::commands::{CommandHistory, DocumentCommand};
    use openscreen_core::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutAssetVideo, AxcutClip, RegionOrigin,
    };

    fn write_speech_pause_speech_wav(path: &Path) {
        let sr = 16_000u32;
        let mut pcm = Vec::new();
        let mut push_tone = |secs: f32, amp: f32| {
            let n = (secs * sr as f32) as usize;
            for i in 0..n {
                let t = i as f32 / sr as f32;
                let s = ((t * 220.0 * std::f32::consts::TAU).sin()
                    + 0.5 * (t * 440.0 * std::f32::consts::TAU).sin())
                    * 0.5
                    * amp;
                let sample = (s.clamp(-1.0, 1.0) * 32_767.0) as i16;
                pcm.extend_from_slice(&sample.to_le_bytes());
            }
        };
        // 1.0s speech -> 1.8s silence -> 1.0s speech (3.8s total)
        push_tone(1.0, 0.35);
        push_tone(1.8, 0.0005);
        push_tone(1.0, 0.35);
        crate::avatar_store::write_pcm16_wav(path, sr, 1, &pcm).unwrap();
    }

    #[test]
    fn detect_document_audio_silences_works_without_transcript_and_undoes_in_one_step() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen-silence-scan-{}",
            openscreen_core::store::next_unique_id("s")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let wav_path = dir.join("take.wav");
        write_speech_pause_speech_wav(&wav_path);

        let mut doc = create_empty_document("sil_p", "Audio Silence", "2026-12-28T00:00:00Z");
        // Explicitly NO transcripts — feature #1721 must work without Whisper!
        assert!(doc.transcripts.is_empty() && doc.transcript.is_none());
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Take".into(),
            original_path: wav_path.to_string_lossy().into_owned(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(3.8),
            size_bytes: None,
            video: Some(AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 30.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "clip_1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(3.8),
            timeline_start_sec: 0.0,
            timeline_end_sec: 3.8,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: String::new(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        let result = detect_document_audio_silences(&doc);
        assert_eq!(result.skipped_reason, None, "{result:?}");
        assert_eq!(result.cuts.len(), 1, "{result:?}");
        assert!(result.cuts[0].start_sec > 1.0 && result.cuts[0].end_sec < 2.8);
        assert!(result.total_cut_sec > 1.0);

        let before = doc.clone();
        let mut history = CommandHistory::default();
        history
            .apply(&mut doc, DocumentCommand::ApplyAudioSilenceCuts { cuts: result.cuts })
            .unwrap();
        assert_eq!(doc.timeline.trim_ranges.len(), 1);
        assert!(history.undo(&mut doc).is_some());
        assert_eq!(doc, before);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detect_document_audio_silences_reports_skipped_reasons_cleanly() {
        let empty = create_empty_document("empty_p", "Empty", "2026-12-28T00:00:00Z");
        let r = detect_document_audio_silences(&empty);
        assert_eq!(r.skipped_reason.as_deref(), Some("no_clips"));
        assert!(r.cuts.is_empty());
    }
}
