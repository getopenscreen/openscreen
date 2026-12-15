//! Real-time audio mixer planner & master A/V clock (`openscreen-core` Phase 3).
//!
//! Replaces Chromium `<video>`/`<audio>` playback elements with deterministic
//! native scheduling across primary recording audio, `muteRanges`, `trimRanges`,
//! speed segments, and auxiliary voiceover/mic/music tracks (`doc.audio_tracks`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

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

/// Lock-free UI <-> native audio engine playback clock bridge.
///
/// - The hardware audio render thread (WASAPI on Windows, CoreAudio/AVAudioEngine on macOS,
///   PipeWire/PulseAudio on Linux) is the **sole** author of playback advancement when active,
///   publishing hardware-heard presentation time (`written - queued_padding`) atomically.
/// - The UI thread reads smoothly interpolated heard time (`read_heard_state`) and submits
///   play/pause/seek requests via atomics — **zero mutex contention** during mouse scrubbing
///   or high-refresh UI ticks.
pub struct AtomicPlaybackClock {
    origin: Instant,
    playing: AtomicBool,
    audio_active: AtomicBool,
    /// Last published hardware-heard timeline position (f64 bits).
    heard_base_bits: AtomicU64,
    /// Last published write-head ceiling (f64 bits) so interpolation stays bounded.
    written_ceil_bits: AtomicU64,
    /// Last published effective playback rate (f64 bits, honoring speed regions).
    rate_bits: AtomicU64,
    /// Monotonic nanoseconds since `origin` when `heard_base_bits` was published.
    publish_ns: AtomicU64,
    /// Pending UI seek target (f64 bits) + generation counter.
    pending_seek_bits: AtomicU64,
    pending_seek_gen: AtomicU64,
    applied_seek_gen: AtomicU64,
    /// Pending UI play/pause toggle generation so UI changes override stale audio state.
    play_cmd_gen: AtomicU64,
    applied_play_gen: AtomicU64,
    play_cmd_val: AtomicBool,
    /// Monotonic floor to prevent sub-millisecond backward jitter between audio wakes.
    last_reported_bits: AtomicU64,
}

impl Default for AtomicPlaybackClock {
    fn default() -> Self {
        Self::new()
    }
}

impl AtomicPlaybackClock {
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
            playing: AtomicBool::new(false),
            audio_active: AtomicBool::new(false),
            heard_base_bits: AtomicU64::new(0.0_f64.to_bits()),
            written_ceil_bits: AtomicU64::new(0.0_f64.to_bits()),
            rate_bits: AtomicU64::new(1.0_f64.to_bits()),
            publish_ns: AtomicU64::new(0),
            pending_seek_bits: AtomicU64::new(0.0_f64.to_bits()),
            pending_seek_gen: AtomicU64::new(0),
            applied_seek_gen: AtomicU64::new(0),
            play_cmd_gen: AtomicU64::new(0),
            applied_play_gen: AtomicU64::new(0),
            play_cmd_val: AtomicBool::new(false),
            last_reported_bits: AtomicU64::new(0.0_f64.to_bits()),
        }
    }

    fn now_ns(&self) -> u64 {
        self.origin.elapsed().as_nanos().min(u64::MAX as u128) as u64
    }

    pub fn set_audio_active(&self, active: bool) {
        self.audio_active.store(active, Ordering::Release);
    }

    pub fn is_audio_active(&self) -> bool {
        self.audio_active.load(Ordering::Acquire)
    }

    /// Windows WASAPI alias for [`Self::set_audio_active`].
    pub fn set_wasapi_active(&self, active: bool) {
        self.set_audio_active(active);
    }

    /// Windows WASAPI alias for [`Self::is_audio_active`].
    pub fn is_wasapi_active(&self) -> bool {
        self.is_audio_active()
    }

    /// Lock-free UI seek request (used on pointer scrub, keyboard step, click-to-seek).
    pub fn request_seek(&self, sec: f64) {
        let clamped = if sec.is_finite() { sec.max(0.0) } else { 0.0 };
        let bits = clamped.to_bits();
        self.pending_seek_bits.store(bits, Ordering::Relaxed);
        self.heard_base_bits.store(bits, Ordering::Relaxed);
        self.written_ceil_bits.store(bits, Ordering::Relaxed);
        self.last_reported_bits.store(bits, Ordering::Relaxed);
        self.publish_ns.store(self.now_ns(), Ordering::Relaxed);
        self.pending_seek_gen.fetch_add(1, Ordering::Release);
    }

    /// Lock-free UI play/pause command.
    pub fn set_playing(&self, playing: bool, current_sec: f64) {
        let clamped = if current_sec.is_finite() {
            current_sec.max(0.0)
        } else {
            0.0
        };
        let bits = clamped.to_bits();
        self.play_cmd_val.store(playing, Ordering::Relaxed);
        self.playing.store(playing, Ordering::Relaxed);
        self.heard_base_bits.store(bits, Ordering::Relaxed);
        self.written_ceil_bits
            .store((clamped + 0.06).to_bits(), Ordering::Relaxed);
        self.last_reported_bits.store(bits, Ordering::Relaxed);
        self.publish_ns.store(self.now_ns(), Ordering::Relaxed);
        self.play_cmd_gen.fetch_add(1, Ordering::Release);
    }

    /// Called by the audio render thread to apply any pending UI seek/play commands
    /// onto `clock` against `doc`. Returns `true` if a seek was applied.
    pub fn drain_commands(&self, clock: &mut MasterAvClock, doc: &AxcutDocument) -> bool {
        let p_gen = self.play_cmd_gen.load(Ordering::Acquire);
        if p_gen != self.applied_play_gen.load(Ordering::Relaxed) {
            let want_play = self.play_cmd_val.load(Ordering::Relaxed);
            clock.playing = want_play;
            self.applied_play_gen.store(p_gen, Ordering::Release);
        }
        let s_gen = self.pending_seek_gen.load(Ordering::Acquire);
        if s_gen != self.applied_seek_gen.load(Ordering::Relaxed) {
            let target = f64::from_bits(self.pending_seek_bits.load(Ordering::Relaxed));
            clock.seek(target, doc);
            self.applied_seek_gen.store(s_gen, Ordering::Release);
            return true;
        }
        false
    }

    /// Published by the audio render thread right after writing a PCM block into the hardware ring.
    pub fn publish_audio_state(
        &self,
        heard_sec: f64,
        written_sec: f64,
        effective_rate: f64,
        playing: bool,
    ) {
        // Ignore stale audio publication if UI just issued a newer seek or play toggle.
        if self.pending_seek_gen.load(Ordering::Acquire)
            != self.applied_seek_gen.load(Ordering::Relaxed)
            || self.play_cmd_gen.load(Ordering::Acquire)
                != self.applied_play_gen.load(Ordering::Relaxed)
        {
            return;
        }
        self.heard_base_bits
            .store(heard_sec.max(0.0).to_bits(), Ordering::Relaxed);
        self.written_ceil_bits
            .store(written_sec.max(heard_sec).max(0.0).to_bits(), Ordering::Relaxed);
        self.rate_bits
            .store(effective_rate.max(0.01).to_bits(), Ordering::Relaxed);
        self.publish_ns.store(self.now_ns(), Ordering::Relaxed);
        self.playing.store(playing, Ordering::Release);
        if !playing {
            self.last_reported_bits
                .store(written_sec.max(0.0).to_bits(), Ordering::Relaxed);
        }
    }

    /// Windows WASAPI alias for [`Self::publish_audio_state`].
    pub fn publish_wasapi_state(
        &self,
        heard_sec: f64,
        written_sec: f64,
        effective_rate: f64,
        playing: bool,
    ) {
        self.publish_audio_state(heard_sec, written_sec, effective_rate, playing);
    }

    /// Lock-free read of smoothly interpolated hardware-heard playback time & playing state.
    pub fn read_heard_state(&self) -> (f64, bool) {
        let playing = self.playing.load(Ordering::Acquire);
        let base = f64::from_bits(self.heard_base_bits.load(Ordering::Relaxed));
        if !playing {
            let ceil = f64::from_bits(self.written_ceil_bits.load(Ordering::Relaxed));
            return (ceil.max(base), false);
        }
        let ceil = f64::from_bits(self.written_ceil_bits.load(Ordering::Relaxed));
        let rate = f64::from_bits(self.rate_bits.load(Ordering::Relaxed)).clamp(0.05, 16.0);
        let pub_ns = self.publish_ns.load(Ordering::Relaxed);
        let now_ns = self.now_ns();
        let elapsed = (now_ns.saturating_sub(pub_ns) as f64 / 1_000_000_000.0).clamp(0.0, 0.030);
        let interp = (base + elapsed * rate).clamp(0.0, ceil.max(base));
        let prev = f64::from_bits(self.last_reported_bits.load(Ordering::Relaxed));
        // Keep forward playback strictly monotonic within small jitter bounds.
        let mono = if interp + 0.050 >= prev && interp < prev {
            prev
        } else {
            interp
        };
        self.last_reported_bits
            .store(mono.to_bits(), Ordering::Relaxed);
        (mono, true)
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

/// Parse a speed multiplier from an `AxcutRange::reason` string such as `"1.50×"`, `"2x"`, or `"0.5×"`.
pub fn parse_speed_multiplier(reason: &str) -> f64 {
    let trimmed = reason.trim();
    if trimmed.is_empty() {
        return 1.5;
    }
    if let Ok(v) = trimmed.trim_end_matches(['×', 'x', 'X']).trim().parse::<f64>() {
        if v.is_finite() && v > 0.0 {
            return v.clamp(0.25, 8.0);
        }
    }
    for tok in trimmed.split_whitespace() {
        let cleaned = tok.trim_matches(|c: char| !c.is_ascii_digit() && c != '.');
        if let Ok(v) = cleaned.parse::<f64>() {
            if v.is_finite() && v > 0.0 {
                return v.clamp(0.25, 8.0);
            }
        }
    }
    1.5
}

/// Resolve active speed multiplier at `timeline_sec` from `doc.timeline.speed_ranges` (canonical)
/// or `legacyEditor.speedRegions` (fallback when `speed_ranges` is empty).
pub fn effective_speed_at(doc: &AxcutDocument, timeline_sec: f64) -> f64 {
    if !doc.timeline.speed_ranges.is_empty() {
        for sp in &doc.timeline.speed_ranges {
            if timeline_sec >= sp.start_sec && timeline_sec < sp.end_sec {
                return parse_speed_multiplier(&sp.reason);
            }
        }
        return 1.0;
    }
    if let Some(editor) = &doc.legacy_editor {
        if let Some(regions) = editor.get("speedRegions").and_then(|v| v.as_array()) {
            let t_ms = timeline_sec * 1000.0;
            for r in regions {
                let s = r.get("startMs").and_then(|v| v.as_f64()).unwrap_or(-1.0);
                let e = r.get("endMs").and_then(|v| v.as_f64()).unwrap_or(-1.0);
                let spd = r.get("speed").and_then(|v| v.as_f64()).unwrap_or(1.0);
                if t_ms >= s && t_ms < e && spd.is_finite() && spd > 0.0 {
                    return spd.clamp(0.25, 8.0);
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
            inserted_speech: None,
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

    #[test]
    fn atomic_playback_clock_syncs_seek_play_and_monotonic_reads() {
        let mut doc = create_empty_document("clk_p", "Clock Test", "2026-01-01T00:00:00Z");
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(12.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 12.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
        });

        let atomic = AtomicPlaybackClock::new();
        assert!(!atomic.is_audio_active());
        atomic.set_audio_active(true);
        assert!(atomic.is_audio_active());
        assert!(atomic.is_wasapi_active());

        let mut master = MasterAvClock::default();
        atomic.set_playing(true, 1.5);
        atomic.request_seek(3.25);
        let sought = atomic.drain_commands(&mut master, &doc);
        assert!(sought);
        assert!(master.playing);
        assert!((master.timeline_sec - 3.25).abs() < 1e-6);

        atomic.publish_audio_state(3.25, 3.35, 1.0, true);
        let (t1, playing1) = atomic.read_heard_state();
        assert!(playing1);
        assert!((3.25..=3.35).contains(&t1));

        // Tiny backward jitter from hardware wake is clamped monotonically.
        atomic.publish_audio_state(3.24, 3.35, 1.0, true);
        let (t2, playing2) = atomic.read_heard_state();
        assert!(playing2);
        assert!(t2 >= t1);
    }
}
