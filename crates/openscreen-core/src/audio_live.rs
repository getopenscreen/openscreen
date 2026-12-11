//! Real-time audio mixer planner & master A/V clock (`openscreen-core` Phase 3).
//!
//! Replaces Chromium `<video>`/`<audio>` playback elements with deterministic
//! native scheduling across primary recording audio, `muteRanges`, `trimRanges`,
//! speed segments, and auxiliary voiceover/mic/music tracks (`doc.audio_tracks`).

use serde::{Deserialize, Serialize};

use crate::document::{AudioTrackKind, AxcutAudioTrack, AxcutDocument};
use crate::timeline::{resolve_native_position, resolve_playback_segments};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AudioSourceKind {
    PrimaryRecording,
    Voiceover,
    Music,
    SoundEffect,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveAudioTrackGain {
    pub track_id: String,
    pub asset_id: String,
    pub kind: AudioSourceKind,
    pub gain: f32,
    pub muted: bool,
    pub source_time_sec: f64,
    pub playback_rate: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioMixerPlan {
    pub timeline_sec: f64,
    pub source_time_sec: Option<f64>,
    pub clip_index: Option<usize>,
    pub playback_rate: f64,
    pub primary_muted: bool,
    pub primary_gain: f32,
    pub tracks: Vec<ActiveAudioTrackGain>,
}

/// Master A/V playback clock advancing through the virtual edited timeline while
/// respecting playable clip/trim topology and regional playback speed.
#[derive(Debug, Clone, PartialEq)]
pub struct MasterAvClock {
    pub timeline_sec: f64,
    pub playing: bool,
    pub user_rate: f64,
    pub mute_recording: bool,
}

impl Default for MasterAvClock {
    fn default() -> Self {
        Self {
            timeline_sec: 0.0,
            playing: false,
            user_rate: 1.0,
            mute_recording: false,
        }
    }
}

impl MasterAvClock {
    pub fn seek(&mut self, timeline_sec: f64, doc: &AxcutDocument) {
        let total = edited_timeline_duration_sec(doc);
        self.timeline_sec = timeline_sec.clamp(0.0, total);
    }

    pub fn advance(&mut self, dt_sec: f64, doc: &AxcutDocument) -> AudioMixerPlan {
        if self.playing && dt_sec.is_finite() && dt_sec > 0.0 {
            let rate = effective_speed_at(doc, self.timeline_sec) * self.user_rate.max(0.1);
            let total = edited_timeline_duration_sec(doc);
            let next = self.timeline_sec + dt_sec * rate;
            if total > 0.0 && next >= total {
                self.timeline_sec = total;
                self.playing = false;
            } else {
                self.timeline_sec = next.max(0.0);
            }
        }
        resolve_audio_mix(doc, self.timeline_sec, self.mute_recording)
    }
}

/// Compute total playable duration of `doc` (or 0 when empty).
pub fn edited_timeline_duration_sec(doc: &AxcutDocument) -> f64 {
    let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
    visible
        .iter()
        .map(|c| c.timeline_end_sec)
        .fold(0.0_f64, f64::max)
}

/// Resolve active speed multiplier at `timeline_sec` from `doc.timeline.speed_ranges` or
/// `legacyEditor.speedRegions`.
pub fn effective_speed_at(doc: &AxcutDocument, timeline_sec: f64) -> f64 {
    if let Some(editor) = &doc.legacy_editor {
        if let Some(regions) = editor.get("speedRegions").and_then(|v| v.as_array()) {
            let t_ms = timeline_sec * 1000.0;
            for r in regions {
                let s = r.get("startMs").and_then(|v| v.as_f64()).unwrap_or(-1.0);
                let e = r.get("endMs").and_then(|v| v.as_f64()).unwrap_or(-1.0);
                let spd = r.get("speed").and_then(|v| v.as_f64()).unwrap_or(1.0);
                if t_ms >= s && t_ms < e && spd.is_finite() && spd > 0.0 {
                    return spd;
                }
            }
        }
    }
    1.0
}

/// Compute exact audio gains, mute gates, and source playheads at `timeline_sec`.
pub fn resolve_audio_mix(
    doc: &AxcutDocument,
    timeline_sec: f64,
    mute_recording: bool,
) -> AudioMixerPlan {
    let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
    let pos = resolve_native_position(timeline_sec, &visible, &doc.timeline.clips);
    let playback_rate = effective_speed_at(doc, timeline_sec);

    let in_mute_range = doc
        .timeline
        .mute_ranges
        .iter()
        .any(|m| timeline_sec >= m.start_sec && timeline_sec < m.end_sec);

    let primary_muted = mute_recording || in_mute_range || pos.is_none();
    let primary_gain = if primary_muted { 0.0 } else { 1.0 };

    let t_ms = timeline_sec * 1000.0;
    let mut tracks = Vec::new();
    for track in &doc.audio_tracks {
        if let Some(active) = evaluate_audio_track(track, t_ms, playback_rate) {
            tracks.push(active);
        }
    }

    AudioMixerPlan {
        timeline_sec,
        source_time_sec: pos.as_ref().map(|p| p.source_time_sec),
        clip_index: pos.as_ref().map(|p| p.clip_index),
        playback_rate,
        primary_muted,
        primary_gain,
        tracks,
    }
}

fn evaluate_audio_track(
    track: &AxcutAudioTrack,
    t_ms: f64,
    playback_rate: f64,
) -> Option<ActiveAudioTrackGain> {
    if t_ms < track.start_ms || t_ms >= track.end_ms {
        return None;
    }
    let dur_ms = (track.end_ms - track.start_ms).max(1.0);
    let elapsed_ms = (t_ms - track.start_ms).max(0.0);
    let remaining_ms = (track.end_ms - t_ms).max(0.0);

    let mut env = 1.0_f64;
    if track.fade_in_ms > 0 {
        let fade_in = (track.fade_in_ms as f64).min(dur_ms);
        env *= (elapsed_ms / fade_in).clamp(0.0, 1.0);
    }
    if track.fade_out_ms > 0 {
        let fade_out = (track.fade_out_ms as f64).min(dur_ms);
        env *= (remaining_ms / fade_out).clamp(0.0, 1.0);
    }

    let muted = track.muted;
    let base_vol = 10.0_f64.powf(track.gain_db / 20.0).clamp(0.0, 4.0);
    let gain = if muted { 0.0 } else { (base_vol * env) as f32 };
    let base_src = track
        .source_start_sec
        .unwrap_or_else(|| track.offset_ms as f64 / 1000.0);
    let source_time_sec = (base_src + elapsed_ms / 1000.0).max(0.0);
    let kind = match track.kind {
        AudioTrackKind::Voiceover => AudioSourceKind::Voiceover,
        AudioTrackKind::Music => AudioSourceKind::Music,
    };

    Some(ActiveAudioTrackGain {
        track_id: track.id.clone(),
        asset_id: track.asset_id.clone(),
        kind,
        gain,
        muted,
        source_time_sec,
        playback_rate,
    })
}

/// Mix stereo interleaved f32 PCM buffers with hard-clipping safety clamp `[-1.0, 1.0]`.
pub fn mix_pcm_buffers(inputs: &[(&[f32], f32)], out_len: usize) -> Vec<f32> {
    let mut mixed = vec![0.0_f32; out_len];
    for &(buf, gain) in inputs {
        if gain <= 0.0 {
            continue;
        }
        for (dst, &src) in mixed.iter_mut().zip(buf.iter()) {
            *dst += src * gain;
        }
    }
    for s in &mut mixed {
        *s = s.clamp(-1.0, 1.0);
    }
    mixed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{
        create_empty_document, AxcutAsset, AssetKind, AxcutClip, AxcutRange, AxcutTrimRange,
        RegionOrigin,
    };

    #[test]
    fn audio_mixer_respects_mute_ranges_trims_fades_and_clock() {
        let mut doc = create_empty_document("aud_p", "Audio Test", "2026-01-01T00:00:00Z");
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
        doc.timeline.mute_ranges.push(AxcutRange {
            start_sec: 4.0,
            end_sec: 6.0,
            reason: "cough".into(),
        });
        doc.audio_tracks.push(AxcutAudioTrack {
            id: "vo_1".into(),
            track_id: None,
            asset_id: "a_vo".into(),
            clip_id: None,
            source_start_sec: Some(0.0),
            source_end_sec: Some(4.0),
            start_ms: 1000.0,
            end_ms: 5000.0,
            kind: AudioTrackKind::Voiceover,
            duration_sec: 4.0,
            offset_ms: 0,
            gain_db: 0.0,
            loop_enabled: false,
            fade_in_ms: 1000,
            fade_out_ms: 1000,
            end_overflow_ms: None,
            muted: false,
            label: "Voiceover".into(),
            origin: RegionOrigin::User,
        });

        // At t = 1.5s: fade-in is 50% -> 0.5 gain; primary unmuted.
        let p1 = resolve_audio_mix(&doc, 1.5, false);
        assert!(!p1.primary_muted);
        assert!((p1.primary_gain - 1.0).abs() < 1e-6);
        assert_eq!(p1.tracks.len(), 1);
        assert!((p1.tracks[0].gain - 0.5).abs() < 1e-5);

        // At t = 4.5s: inside mute_range [4.0, 6.0] -> primary muted; voiceover fade-out is 50% -> 0.5 gain.
        let p2 = resolve_audio_mix(&doc, 4.5, false);
        assert!(p2.primary_muted);
        assert!((p2.primary_gain - 0.0).abs() < 1e-6);
        assert!((p2.tracks[0].gain - 0.5).abs() < 1e-5);

        // Clock stops cleanly at end of trimmed duration (10 - 2 = 8s).
        let mut clock = MasterAvClock {
            playing: true,
            ..Default::default()
        };
        let end_plan = clock.advance(20.0, &doc);
        assert!(!clock.playing);
        assert!((end_plan.timeline_sec - 8.0).abs() < 1e-6);

        // PCM mix clamps safely
        let mixed = mix_pcm_buffers(&[(&[0.8, -0.8], 1.0), (&[0.5, -0.5], 1.0)], 2);
        assert_eq!(mixed, vec![1.0, -1.0]);
    }
}
