//! Real-time audio mixer planner & master A/V clock (`openscreen-core` Phase 3).
//!
//! Replaces Chromium `<video>`/`<audio>` playback elements with deterministic
//! native scheduling across primary recording audio, `muteRanges`, `trimRanges`,
//! speed segments, and auxiliary voiceover/mic/music tracks (`doc.audio_tracks`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::clip_sound::{self, Curve};
use crate::document::{AudioTrackKind, AxcutAudioTrack, AxcutDocument, LoudnessPreset};
use crate::timeline::{
    is_raw_sec_kept, kept_raw_spans, kept_span_containing_raw, next_kept_raw_start_at_or_after,
    output_duration_of_raw_span, project_playback_sec_to_raw_timeline,
    project_raw_timeline_sec_to_playback, resolve_native_position, resolve_playback_segments,
    total_programme_duration_sec, Interval, SpeedSpan,
};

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_asset_id: Option<String>,
    pub playback_rate: f64,
    pub primary_muted: bool,
    pub primary_gain: f32,
    #[serde(default)]
    pub mix_to_mono: bool,
    #[serde(default)]
    pub loudness_preset: LoudnessPreset,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loudness_target_lufs: Option<f64>,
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
    /// Seek on the RAW timeline ruler (allows pausing/scrubbing freely inside cuts, matching v2.5.0).
    pub fn seek(&mut self, timeline_sec: f64, doc: &AxcutDocument) {
        let total = raw_timeline_duration_sec(doc);
        let safe = if timeline_sec.is_finite() {
            timeline_sec
        } else {
            0.0
        };
        self.timeline_sec = safe.clamp(0.0, total);
    }

    /// Advance the master playback clock by `dt_sec` of wall-clock playback time, automatically
    /// skipping all `trim_ranges` (cuts) and integrating regional playback speed (`speed_ranges`).
    pub fn advance(&mut self, dt_sec: f64, doc: &AxcutDocument) -> AudioMixerPlan {
        if self.playing && dt_sec.is_finite() && dt_sec > 0.0 {
            let kept = kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges);
            if kept.is_empty() {
                // Unclipped/empty timeline fallback
                let total = raw_timeline_duration_sec(doc);
                let rate = effective_speed_at(doc, self.timeline_sec) * self.user_rate.max(0.1);
                let next = self.timeline_sec + dt_sec * rate;
                if total > 0.0 && next >= total {
                    self.timeline_sec = total;
                    self.playing = false;
                } else {
                    self.timeline_sec = next.max(0.0);
                }
            } else {
                let speeds = doc_speed_spans(doc);
                let total_prog = total_programme_duration_sec(
                    &doc.timeline.clips,
                    &doc.timeline.trim_ranges,
                    &speeds,
                );
                let last_raw_end = kept.last().map_or(0.0, |s| s.end_sec);
                let cur_prog = project_raw_timeline_sec_to_playback(
                    &doc.timeline.clips,
                    &doc.timeline.trim_ranges,
                    self.timeline_sec,
                    &speeds,
                );
                let next_prog = cur_prog + dt_sec * self.user_rate.max(0.1);
                if total_prog <= 0.0 || next_prog >= total_prog - 1e-9 {
                    self.timeline_sec = last_raw_end;
                    self.playing = false;
                } else {
                    self.timeline_sec = project_playback_sec_to_raw_timeline(
                        &doc.timeline.clips,
                        &doc.timeline.trim_ranges,
                        next_prog,
                        &speeds,
                    );
                }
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

/// Compute total RAW timeline ruler duration of `doc` (including trimmed spans, matching v2.5.0).
pub fn raw_timeline_duration_sec(doc: &AxcutDocument) -> f64 {
    let clip_end = doc
        .timeline
        .clips
        .iter()
        .map(|c| {
            let src_end = c.resolved_source_end_sec();
            if src_end > c.source_start_sec {
                c.timeline_start_sec + (src_end - c.source_start_sec)
            } else {
                c.timeline_end_sec
            }
        })
        .fold(0.0_f64, f64::max);
    clip_end.max(edited_timeline_duration_sec(doc))
}

/// Compute total playable duration of `doc` after subtracting trims (without speed scaling).
pub fn edited_timeline_duration_sec(doc: &AxcutDocument) -> f64 {
    let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
    visible
        .iter()
        .map(|c| c.timeline_end_sec)
        .fold(0.0_f64, f64::max)
}

/// Extract canonical RAW-ruler speed spans from `doc.timeline.speed_ranges` or `legacyEditor.speedRegions`.
pub fn doc_speed_spans(doc: &AxcutDocument) -> Vec<SpeedSpan> {
    if !doc.timeline.speed_ranges.is_empty() {
        return doc
            .timeline
            .speed_ranges
            .iter()
            .filter(|sp| sp.start_sec.is_finite() && sp.end_sec.is_finite() && sp.end_sec > sp.start_sec)
            .map(|sp| SpeedSpan {
                start_sec: sp.start_sec.max(0.0),
                end_sec: sp.end_sec.max(0.0),
                speed: parse_speed_multiplier(&sp.reason),
            })
            .collect();
    }
    if let Some(editor) = &doc.legacy_editor {
        if let Some(regions) = editor.get("speedRegions").and_then(|v| v.as_array()) {
            return regions
                .iter()
                .filter_map(|r| {
                    let s = r.get("startMs")?.as_f64()? / 1000.0;
                    let e = r.get("endMs")?.as_f64()? / 1000.0;
                    let spd = r.get("speed")?.as_f64()?;
                    if s.is_finite() && e.is_finite() && e > s && spd.is_finite() && spd > 0.0 {
                        Some(SpeedSpan {
                            start_sec: s.max(0.0),
                            end_sec: e.max(0.0),
                            speed: crate::timeline::clamp_playback_speed(spd),
                        })
                    } else {
                        None
                    }
                })
                .collect();
        }
    }
    Vec::new()
}

/// Project a RAW ruler timestamp onto trim- & speed-adjusted output programme seconds.
pub fn project_doc_raw_to_programme_sec(doc: &AxcutDocument, raw_sec: f64) -> f64 {
    let speeds = doc_speed_spans(doc);
    project_raw_timeline_sec_to_playback(&doc.timeline.clips, &doc.timeline.trim_ranges, raw_sec, &speeds)
}

/// Inverse projection: map an output programme timestamp back to its RAW ruler second.
pub fn project_doc_programme_to_raw_sec(doc: &AxcutDocument, prog_sec: f64) -> f64 {
    let speeds = doc_speed_spans(doc);
    project_playback_sec_to_raw_timeline(&doc.timeline.clips, &doc.timeline.trim_ranges, prog_sec, &speeds)
}

/// Total wall-clock output duration of `doc` accounting for both `trim_ranges` and `speed_ranges`.
pub fn total_programme_duration_sec_for_doc(doc: &AxcutDocument) -> f64 {
    let speeds = doc_speed_spans(doc);
    total_programme_duration_sec(&doc.timeline.clips, &doc.timeline.trim_ranges, &speeds)
}

/// Which clock the editor's timeline timecode displays (`#1806`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransportClockMode {
    /// Raw timeline ruler time (matches the ruler under it, including cuts and unscaled speeds).
    #[default]
    Timeline,
    /// Exported video time, after cuts (`trim_ranges`) and speed regions (`speed_ranges`).
    Output,
}

impl TransportClockMode {
    pub const fn toggled(self) -> Self {
        match self {
            Self::Timeline => Self::Output,
            Self::Output => Self::Timeline,
        }
    }

    pub const fn is_output(self) -> bool {
        matches!(self, Self::Output)
    }
}

/// Complete readout for clickable timeline timecode toggles across Windows, macOS, and Linux.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransportClockReadout {
    pub mode: TransportClockMode,
    pub shown_current_sec: f64,
    pub shown_total_sec: f64,
    pub raw_current_sec: f64,
    pub raw_total_sec: f64,
    pub output_current_sec: f64,
    pub output_total_sec: f64,
}

/// Elapsed and total playback seconds for editor clocks. The mixer keeps raw
/// overhang to skip audio past the last frame. A transport instead stops at
/// the last kept frame, including when a trim removes the entire final clip.
pub fn transport_times(doc: &AxcutDocument, raw_sec: f64) -> (f64, f64) {
    let speeds = doc_speed_spans(doc);
    let kept = kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges);
    let (elapsed, total) = crate::timeline::playback_position_and_duration(&kept, raw_sec, &speeds);
    (elapsed.min(total), total)
}

/// Compute both raw timeline time and real exported duration (after trims & speed regions),
/// plus the currently shown pair for `mode` (`#1806` SSOT).
pub fn transport_clock_readout(
    doc: &AxcutDocument,
    raw_sec: f64,
    mode: TransportClockMode,
) -> TransportClockReadout {
    let raw_total_sec = raw_timeline_duration_sec(doc).max(0.0);
    let raw_current_sec = if raw_sec.is_finite() {
        raw_sec.clamp(0.0, raw_total_sec)
    } else {
        0.0
    };
    let (output_current_sec, output_total_sec) = transport_times(doc, raw_current_sec);
    let (shown_current_sec, shown_total_sec) = match mode {
        TransportClockMode::Timeline => (raw_current_sec, raw_total_sec),
        TransportClockMode::Output => (output_current_sec, output_total_sec),
    };
    TransportClockReadout {
        mode,
        shown_current_sec,
        shown_total_sec,
        raw_current_sec,
        raw_total_sec,
        output_current_sec,
        output_total_sec,
    }
}

/// First playable RAW timestamp (non-zero when the head of clip 0 is trimmed).
pub fn first_kept_raw_start_sec(doc: &AxcutDocument) -> f64 {
    kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges)
        .first()
        .map_or(0.0, |s| s.start_sec)
}

/// Last playable RAW timestamp (equals raw clip end unless the tail is trimmed).
pub fn last_kept_raw_end_sec(doc: &AxcutDocument) -> f64 {
    kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges)
        .last()
        .map_or_else(|| raw_timeline_duration_sec(doc), |s| s.end_sec)
}

/// First kept RAW timestamp at or after `raw_sec` (returns `None` when past the last kept span).
pub fn next_kept_raw_start_for_doc(doc: &AxcutDocument, raw_sec: f64) -> Option<f64> {
    let kept = kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges);
    if kept.is_empty() {
        return Some(raw_sec.clamp(0.0, raw_timeline_duration_sec(doc)));
    }
    next_kept_raw_start_at_or_after(raw_sec, &kept)
}

/// Retreat a RAW timestamp backwards by `delta_prog_sec` of wall-clock programme time (used to
/// compensate hardware audio ring-buffer latency without ever backing into a trimmed cut!).
pub fn retreat_raw_by_programme_sec(doc: &AxcutDocument, raw_sec: f64, delta_prog_sec: f64) -> f64 {
    if !delta_prog_sec.is_finite() || delta_prog_sec <= 0.0 {
        return raw_sec.max(0.0);
    }
    let kept = kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges);
    if kept.is_empty() {
        let rate = effective_speed_at(doc, raw_sec).max(0.1);
        return (raw_sec - delta_prog_sec * rate).max(0.0);
    }
    let speeds = doc_speed_spans(doc);
    let cur_prog =
        project_raw_timeline_sec_to_playback(&doc.timeline.clips, &doc.timeline.trim_ranges, raw_sec, &speeds);
    let target_prog = (cur_prog - delta_prog_sec).max(0.0);
    project_playback_sec_to_raw_timeline(&doc.timeline.clips, &doc.timeline.trim_ranges, target_prog, &speeds)
}

/// Cap an audio clock's interpolation ceiling to the end of the kept span containing `heard_raw_sec`,
/// preventing `AtomicPlaybackClock::read_heard_state` from ever gliding into a cut gap.
pub fn heard_ceiling_in_kept_span(
    doc: &AxcutDocument,
    heard_raw_sec: f64,
    written_raw_sec: f64,
) -> f64 {
    let kept = kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges);
    if let Some(span) = kept_span_containing_raw(heard_raw_sec, &kept) {
        if written_raw_sec >= heard_raw_sec {
            return written_raw_sec.min(span.end_sec).max(heard_raw_sec);
        }
        return span.end_sec.max(heard_raw_sec);
    }
    written_raw_sec.max(heard_raw_sec)
}

/// Wall-clock duration (seconds) from `raw_sec` until the next cut boundary, clip boundary, or
/// speed-region edge, mute or narration change. Split PCM blocks there so a replacement word
/// never starts late or spills across the original recording.
pub fn next_playback_boundary_dt_sec(
    doc: &AxcutDocument,
    raw_sec: f64,
    user_rate: f64,
) -> Option<f64> {
    let kept = kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges);
    let span = kept_span_containing_raw(raw_sec, &kept)?;
    let speeds = doc_speed_spans(doc);
    let mut next_edge = span.end_sec;
    let mut consider = |edge: f64| {
        if edge > raw_sec + 1e-6 && edge < next_edge {
            next_edge = edge;
        }
    };
    for sp in &speeds {
        consider(sp.start_sec);
        consider(sp.end_sec);
    }
    for mute in &doc.timeline.mute_ranges {
        consider(mute.start_sec);
        consider(mute.end_sec);
    }
    for track in &doc.audio_tracks {
        if let Some(window) = narration_window(doc, track) {
            consider(window.raw.start_sec);
            consider(window.raw.end_sec);
        }
    }
    // Independent takes play at 1x. Their stop can fall inside a block
    // even when the picture is still within one unbroken speed region.
    for piece in voiceover_pieces(doc, &kept, &speeds) {
        let end = piece.start_sec + (piece.source.end_sec - piece.source.start_sec);
        for at in [piece.start_sec, end] {
            consider(crate::timeline::playback_to_raw_in_spans(&kept, at, &speeds));
        }
    }
    let out_dt = output_duration_of_raw_span(raw_sec, next_edge, &speeds);
    if out_dt > 1e-9 {
        Some(out_dt / user_rate.max(0.1))
    } else {
        None
    }
}

/// Parse a speed multiplier from an `AxcutRange::reason` string such as `"1.50×"`, `"2x"`, or `"0.5×"`.
pub fn parse_speed_multiplier(reason: &str) -> f64 {
    let trimmed = reason.trim();
    if trimmed.is_empty() {
        return 1.5;
    }
    if let Ok(v) = trimmed.trim_end_matches(['×', 'x', 'X']).trim().parse::<f64>() {
        if v.is_finite() && v > 0.0 {
            return crate::timeline::clamp_playback_speed(v);
        }
    }
    for tok in trimmed.split_whitespace() {
        let cleaned = tok.trim_matches(|c: char| !c.is_ascii_digit() && c != '.');
        if let Ok(v) = cleaned.parse::<f64>() {
            if v.is_finite() && v > 0.0 {
                return crate::timeline::clamp_playback_speed(v);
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
                    return crate::timeline::clamp_playback_speed(spd);
                }
            }
        }
    }
    1.0
}

/// Stable project identifiers. Both are attached to a clip, never to an independent audio row.
pub const NARRATION: &str = "narration";
pub const GENERATED_NARRATION: &str = "narration.generated";

/// Only legacy standalone takes have their own caption lane and STT pass.
/// Clip narration is already transcribed in its host's word stream.
pub fn is_legacy_voiceover(track: &AxcutAudioTrack) -> bool {
    track.kind == AudioTrackKind::Voiceover && !is_narration(track)
}

/// Beds and loops play through cuts. A standalone take instead skips the
/// words under a cut, and clip narration uses the host recording clock.
pub(crate) fn plays_continuously(track: &AxcutAudioTrack) -> bool {
    track.kind == AudioTrackKind::Music || (track.loop_enabled && is_legacy_voiceover(track))
}

/// A standalone take imported from v2.5. Its head follows the edited film,
/// then its file plays at 1x. A cut skips the matching part of the take.
/// Narration attached to a clip uses the clip clock instead.
pub(crate) struct VoiceoverPiece<'a> {
    pub track: &'a AxcutAudioTrack,
    pub start_sec: f64,
    pub source: Interval,
    pub fade_in_ms: u64,
    pub fade_out_ms: u64,
}

pub(crate) fn voiceover_pieces<'a>(
    doc: &'a AxcutDocument,
    kept: &[Interval],
    speeds: &[SpeedSpan],
) -> Vec<VoiceoverPiece<'a>> {
    let mut tracks: Vec<_> = doc.audio_tracks.iter()
        .filter(|t| is_legacy_voiceover(t) && !t.loop_enabled && !t.muted)
        .collect();
    tracks.sort_by(|a, b| {
        a.track_id.as_ref().unwrap_or(&a.id).cmp(b.track_id.as_ref().unwrap_or(&b.id))
            .then_with(|| a.start_ms.total_cmp(&b.start_ms))
    });
    let mut pieces: Vec<VoiceoverPiece<'a>> = Vec::new();
    let mut tracks = tracks.into_iter().peekable();
    while let Some(t) = tracks.next() {
        let start = t.start_ms / 1000.;
        let mut end_ms = t.end_ms;
        let mut fade_out_ms = t.fade_out_ms;
        // An anchored fragment's source bounds belong to the picture. The
        // take's file position lives in offsetMs, including on duplicates.
        let offset = if t.clip_id.is_none() && t.offset_ms == 0 {
            t.source_start_sec.unwrap_or(0.).max(0.)
        } else {
            t.offset_ms as f64 / 1000.
        };
        // A clip boundary alone must not restart a 1x voice under a speedup.
        while let Some(next) = tracks.next_if(|next| {
            t.track_id.is_some() && t.track_id == next.track_id && t.asset_id == next.asset_id
                && t.gain_db == next.gain_db && fade_out_ms == 0 && next.fade_in_ms == 0
                && (end_ms - next.start_ms).abs() < 0.001
                && (offset * 1000. + end_ms - t.start_ms - next.offset_ms as f64).abs() <= 1.
        }) {
            end_ms = next.end_ms;
            fade_out_ms = next.fade_out_ms;
        }
        let duration = doc.assets.iter().find(|a| a.id == t.asset_id)
            .and_then(|a| a.duration_sec).filter(|s| *s > 0.).unwrap_or(t.duration_sec);
        let mut end = end_ms / 1000.;
        if duration > 0. {
            end = end.min(start + duration - offset);
        }
        if t.clip_id.is_none() {
            if let Some(tail) = t.source_end_sec {
                end = end.min(start + tail - offset);
            }
        }
        let first = pieces.len();
        let mut previous_end = None;
        for span in kept {
            let a = span.start_sec.max(start);
            let b = span.end_sec.min(end);
            if b <= a {
                continue;
            }
            if previous_end.is_some_and(|last: f64| (last - a).abs() <= 1e-9) {
                pieces.last_mut().unwrap().source.end_sec = offset + (b - start);
            } else {
                pieces.push(VoiceoverPiece {
                    track: t,
                    start_sec: crate::timeline::playback_position_and_duration(kept, a, speeds).0,
                    source: Interval { start_sec: offset + (a - start), end_sec: offset + (b - start) },
                    fade_in_ms: if pieces.len() == first { t.fade_in_ms } else { 0 },
                    fade_out_ms: 0,
                });
            }
            previous_end = Some(b);
        }
        // Only a later piece of this same take can stop a sped-up overlap.
        let mut next = None;
        for piece in pieces[first..].iter_mut().rev() {
            if let Some(head) = next {
                let stop = piece.source.start_sec + (head - piece.start_sec);
                piece.source.end_sec = piece.source.end_sec.min(stop);
            } else {
                piece.fade_out_ms = fade_out_ms;
            }
            next = Some(piece.start_sec);
        }
    }
    pieces
}

pub fn is_generated_narration(track: &AxcutAudioTrack) -> bool {
    track.kind == AudioTrackKind::Voiceover && track.track_id.as_deref() == Some(GENERATED_NARRATION)
}

/// Transcript narration is attached to one clip occurrence. Its source bounds index
/// the HOST footage, whereas offset_ms indexes the take. Never interpret a nonzero
/// screen in-point as a WAV offset or fall back to another copy of the same asset.
pub fn is_narration(track: &AxcutAudioTrack) -> bool {
    track.kind == AudioTrackKind::Voiceover
        && matches!(track.track_id.as_deref(), Some(NARRATION | GENERATED_NARRATION))
}

#[derive(Clone, Copy)]
pub struct NarrationWindow {
    pub raw: Interval,
    pub wav_offset_sec: f64,
}

fn narration_window(
    doc: &AxcutDocument,
    track: &AxcutAudioTrack,
) -> Option<NarrationWindow> {
    if !is_narration(track) || track.muted {
        return None;
    }
    let id = track.clip_id.as_deref()?;
    let clip = doc.timeline.clips.iter().find(|c| c.id == id)?;
    let from = track.source_start_sec?;
    let to = track.source_end_sec?;
    if !from.is_finite() || !to.is_finite() {
        return None;
    }
    let start = from.max(clip.source_start_sec);
    let end = to.min(clip.resolved_source_end_sec());
    let base = clip.timeline_start_sec - clip.source_start_sec;
    let raw = Interval {
        start_sec: base + start,
        end_sec: (base + end).min(clip.timeline_end_sec),
    };
    (raw.end_sec > raw.start_sec).then_some(NarrationWindow {
        raw,
        wav_offset_sec: track.offset_ms as f64 / 1000.0 + (start - from),
    })
}

/// The single audible projection for preview, export, the transcript and lip-sync.
/// A render masks a microphone take only inside its own clip-local span. Neither
/// the underlying WAV nor its offset changes. At playback time, discard unrelated
/// spans before looking for overlapping replacements.
pub fn audible_narration(
    doc: &AxcutDocument,
    at: Option<f64>,
) -> impl Iterator<Item = (&AxcutAudioTrack, NarrationWindow)> {
    let contains = move |r: Interval| at.is_none_or(|t| t >= r.start_sec && t < r.end_sec);
    doc.audio_tracks.iter().filter_map(move |t| {
        let w = narration_window(doc, t)?;
        contains(w.raw).then_some((t, w))
    }).flat_map(move |(t, w)| {
        let mut parts = None;
        if !is_generated_narration(t) {
            for other in &doc.audio_tracks {
                if other.clip_id != t.clip_id || !is_generated_narration(other) {
                    continue;
                }
                let Some(mask) = narration_window(doc, other) else { continue };
                if mask.raw.start_sec < w.raw.end_sec && mask.raw.end_sec > w.raw.start_sec {
                    let before = parts.as_deref().unwrap_or(std::slice::from_ref(&w.raw));
                    parts = Some(crate::timeline::subtract_interval(before, mask.raw));
                }
            }
        }
        let whole = parts.is_none().then_some(w.raw);
        whole.into_iter().chain(parts.into_iter().flatten())
            .filter(move |r| contains(*r))
            .map(move |raw| (t, NarrationWindow {
                raw,
                wav_offset_sec: w.wav_offset_sec + (raw.start_sec - w.raw.start_sec),
            }))
    })
}

/// Compute exact audio gains, mute gates, and source playheads at RAW `timeline_sec`.
pub fn resolve_audio_mix(
    doc: &AxcutDocument,
    timeline_sec: f64,
    mute_recording: bool,
) -> AudioMixerPlan {
    let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
    let kept = kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges);
    let in_kept = kept.is_empty() || is_raw_sec_kept(timeline_sec, &kept);
    let pos = resolve_native_position(timeline_sec, &visible, &doc.timeline.clips);
    let playback_rate = effective_speed_at(doc, timeline_sec);

    let in_mute_range = doc
        .timeline
        .mute_ranges
        .iter()
        .any(|m| timeline_sec >= m.start_sec && timeline_sec < m.end_sec);

    let silent = mute_recording || crate::scene::recording_muted(doc) || !in_kept || pos.is_none();
    let mut voice_muted = in_mute_range;

    // Independent tracks (voiceover / music) are placed in output programme time and play at
    // their natural 1.0× speed (never sped up by video speed regions, matching v2.5.0 `VirtualPreview`).
    let speeds = doc_speed_spans(doc);
    let output_time_sec =
        crate::timeline::playback_position_and_duration(&kept, timeline_sec, &speeds).0;
    let mut tracks = Vec::new();
    let voice_gain = clip_sound::gain_at(doc, timeline_sec, Curve::Voice);
    let others_gain = clip_sound::gain_at(doc, timeline_sec, Curve::Others);
    for piece in voiceover_pieces(doc, &kept, &speeds) {
        let local = output_time_sec - piece.start_sec;
        let len = piece.source.end_sec - piece.source.start_sec;
        if local >= 0. && local < len {
            tracks.push(ActiveAudioTrackGain {
                track_id: piece.track.id.clone(),
                asset_id: piece.track.asset_id.clone(),
                kind: AudioSourceKind::Voiceover,
                gain: gain_with_fades(piece.track, len, local, piece.fade_in_ms, piece.fade_out_ms)
                    * clip_sound::track_keys_gain(piece.track, piece.source.start_sec + local)
                    * voice_gain,
                muted: false,
                source_time_sec: piece.source.start_sec + local,
                playback_rate: 1.,
            });
        }
    }
    for track in doc.audio_tracks.iter().filter(|t| plays_continuously(t)) {
        if let Some(mut active) = evaluate_audio_track(doc, track, output_time_sec, &speeds) {
            if active.kind == AudioSourceKind::Voiceover {
                active.gain *= voice_gain;
            }
            tracks.push(active);
        }
    }
    if in_kept && pos.is_some() {
        for (track, window) in audible_narration(doc, Some(timeline_sec)) {
            let raw = window.raw;
            voice_muted = true;
            let local = timeline_sec - raw.start_sec;
            tracks.push(ActiveAudioTrackGain {
                track_id: track.id.clone(),
                asset_id: track.asset_id.clone(),
                kind: AudioSourceKind::Voiceover,
                gain: track_gain(track, raw.end_sec - raw.start_sec, local) * voice_gain,
                muted: false,
                source_time_sec: window.wav_offset_sec + local,
                playback_rate,
            });
        }
    }

    // A take that keeps its two sounds apart (or has Speaker Echo Cancellation active) plays both
    // files, each on its own line. They carry speech like the recording did, so music ducks under
    // them the same way. Where the voice was erased or replaced, the system sound plays on alone.
    let mut primary_muted = silent || voice_muted;
    if let Some(p) = pos.as_ref().filter(|_| !silent) {
        let apart = crate::take_sounds::use_apart_for_clip(doc, &p.clip);
        primary_muted |= apart;
        for (source, gain) in [(crate::take_sounds::VOICE, voice_gain), (crate::take_sounds::SYSTEM, others_gain)] {
            let id = format!("{}{source}", p.clip.asset_id);
            let plays = if voice_muted {
                source == crate::take_sounds::SYSTEM && crate::take_sounds::planned(doc, &id).is_some()
            } else {
                apart
            };
            if !plays {
                continue;
            }
            tracks.push(ActiveAudioTrackGain {
                track_id: id.clone(),
                asset_id: id,
                kind: AudioSourceKind::Voiceover,
                gain,
                muted: false,
                source_time_sec: p.source_time_sec,
                playback_rate,
            });
        }
    }

    let master_gain = crate::scene::audio_gain_linear(doc);
    for t in &mut tracks {
        t.gain *= master_gain;
    }

    let preset = doc.loudness_preset();
    AudioMixerPlan {
        timeline_sec,
        source_time_sec: pos.as_ref().map(|p| p.source_time_sec),
        clip_index: pos.as_ref().map(|p| p.clip_index),
        primary_asset_id: pos.as_ref().map(|p| p.clip.asset_id.clone()),
        playback_rate,
        primary_muted,
        primary_gain: if primary_muted { 0.0 } else { master_gain * voice_gain },
        mix_to_mono: doc.mix_to_mono(),
        loudness_preset: preset,
        loudness_target_lufs: preset.target_lufs(),
        tracks,
    }
}

/// Music steps back by 10 dB while a voice plays, like in the export.
pub fn duck_music(plan: &mut AudioMixerPlan) {
    let speech = (!plan.primary_muted && plan.primary_gain > 0.01)
        || plan.tracks.iter().any(|t| !t.muted && t.gain > 0.01 && t.kind == AudioSourceKind::Voiceover);
    if speech {
        for t in plan.tracks.iter_mut().filter(|t| t.kind == AudioSourceKind::Music) {
            t.gain *= 0.316_227_76;
        }
    }
}

fn evaluate_audio_track(
    doc: &AxcutDocument,
    track: &AxcutAudioTrack,
    output_time_sec: f64,
    speeds: &[SpeedSpan],
) -> Option<ActiveAudioTrackGain> {
    let raw_start = (track.start_ms / 1000.0).max(0.0);
    let raw_end = (track.end_ms / 1000.0).max(raw_start);
    let output_start = project_raw_timeline_sec_to_playback(
        &doc.timeline.clips,
        &doc.timeline.trim_ranges,
        raw_start,
        speeds,
    );
    // Span is measured trim-compressed without speed scaling (matches v2.5.0 `VirtualPreview.tsx:1143`).
    let trim_span_sec = (project_raw_timeline_sec_to_playback(
        &doc.timeline.clips,
        &doc.timeline.trim_ranges,
        raw_end,
        &[],
    ) - project_raw_timeline_sec_to_playback(
        &doc.timeline.clips,
        &doc.timeline.trim_ranges,
        raw_start,
        &[],
    ))
    .max(0.0);
    let overflow_sec = if track.kind == AudioTrackKind::Music {
        track.end_overflow_ms.unwrap_or(0) as f64 / 1000.0
    } else {
        0.0
    };
    let playback_span_sec = trim_span_sec + overflow_sec;
    if playback_span_sec <= 1e-6 {
        return None;
    }
    let local_sec = output_time_sec - output_start;
    if local_sec < 0.0 || local_sec >= playback_span_sec {
        return None;
    }

    let muted = track.muted;
    let base_src = clip_sound::track_source_start(track);
    let gain = track_gain(track, playback_span_sec, local_sec)
        * clip_sound::track_keys_gain(track, base_src + local_sec);
    let source_time_sec = clip_sound::track_source_at(track, playback_span_sec, local_sec)?;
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
        playback_rate: 1.0,
    })
}

fn track_gain(track: &AxcutAudioTrack, playback_span_sec: f64, local_sec: f64) -> f32 {
    gain_with_fades(track, playback_span_sec, local_sec, track.fade_in_ms, track.fade_out_ms)
}

fn gain_with_fades(
    track: &AxcutAudioTrack, playback_span_sec: f64, local_sec: f64, fade_in_ms: u64, fade_out_ms: u64,
) -> f32 {
    if track.muted {
        return 0.0;
    }
    let dur_ms = (playback_span_sec * 1000.0).max(1.0);
    let elapsed_ms = (local_sec * 1000.0).max(0.0);
    let remaining_ms = ((playback_span_sec - local_sec) * 1000.0).max(0.0);
    let mut env = 1.0_f64;
    if fade_in_ms > 0 {
        let fade_in = (fade_in_ms as f64).min(dur_ms);
        env *= (elapsed_ms / fade_in).clamp(0.0, 1.0);
    }
    if fade_out_ms > 0 {
        let fade_out = (fade_out_ms as f64).min(dur_ms);
        env *= (remaining_ms / fade_out).clamp(0.0, 1.0);
    }
    let base_vol = 10.0_f64.powf(track.gain_db / 20.0).clamp(0.0, 4.0);
    (base_vol * env) as f32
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
    fn speed_limits_match_v25_for_both_audio_and_programme_time() {
        use crate::timeline::output_duration_of_raw_span;
        assert_eq!(parse_speed_multiplier("16×"), 16.0);
        assert_eq!(parse_speed_multiplier("32x"), 16.0);
        assert_eq!(parse_speed_multiplier("0.1x"), 0.25);
        let mut doc = create_empty_document("fast", "Fast", "2026-01-01T00:00:00Z");
        doc.legacy_editor = Some(serde_json::json!({
            "speedRegions": [{"startMs": 0.0, "endMs": 16000.0, "speed": 16.0}]
        }));
        let speeds = doc_speed_spans(&doc);
        assert_eq!(effective_speed_at(&doc, 1.0), 16.0);
        assert_eq!(output_duration_of_raw_span(0.0, 16.0, &speeds), 1.0);
        assert_eq!(output_duration_of_raw_span(0.0, 20.0, &speeds), 5.0);
        crate::timeline::pills::prepare_clip_edit(&mut doc);
        assert_eq!(doc.timeline.speed_ranges[0].reason, "16×");
        assert_eq!(doc_speed_spans(&doc)[0].speed, 16.0);
    }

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
            loop_start_sec: None,
            fade_in_ms: 1000,
            fade_out_ms: 1000,
            end_overflow_ms: None,
            muted: false,
            label: "Voiceover".into(),
            origin: RegionOrigin::User,
            level_keys: Vec::new(),
        });

        // At t = 1.5s: fade-in is 50% -> 0.5 gain; primary unmuted and resolves primary_asset_id.
        let p1 = resolve_audio_mix(&doc, 1.5, false);
        assert!(!p1.primary_muted);
        assert!((p1.primary_gain - 1.0).abs() < 1e-6);
        assert_eq!(p1.primary_asset_id.as_deref(), Some("a1"));
        assert_eq!(p1.tracks.len(), 1);
        assert!((p1.tracks[0].gain - 0.5).abs() < 1e-5);
        assert!((p1.tracks[0].playback_rate - 1.0).abs() < 1e-6);

        // Inside the cut [2.0, 4.0]: primary recording is muted when scrubbed/paused.
        let p_cut = resolve_audio_mix(&doc, 3.0, false);
        assert!(p_cut.primary_muted);

        // At t = 4.5s (segment 2, clip_index = 1): inside mute_range [4.0, 6.0] -> primary muted;
        // primary_asset_id still resolves "a1" (fixes post-cut WASAPI silence!), and voiceover fade-out is 50%.
        let p2 = resolve_audio_mix(&doc, 4.5, false);
        assert!(p2.primary_muted);
        assert!((p2.primary_gain - 0.0).abs() < 1e-6);
        assert_eq!(p2.clip_index, Some(1));
        assert_eq!(p2.primary_asset_id.as_deref(), Some("a1"));
        assert!((p2.tracks[0].gain - 0.5).abs() < 1e-5);

        // Playback skips the cut [2.0, 4.0] seamlessly and stops cleanly at RAW end (10.0s, NOT 8.0s)!
        let mut clock = MasterAvClock {
            playing: true,
            ..Default::default()
        };
        let p_pre = clock.advance(1.9, &doc);
        assert!(clock.playing);
        assert!((p_pre.timeline_sec - 1.9).abs() < 1e-6);
        let p_post = clock.advance(0.2, &doc);
        assert!(clock.playing);
        assert!(
            (p_post.timeline_sec - 4.1).abs() < 1e-6,
            "playhead must jump across cut [2.0, 4.0] from 1.9 -> 4.1, got {}",
            p_post.timeline_sec
        );
        let end_plan = clock.advance(20.0, &doc);
        assert!(!clock.playing);
        assert!(
            (end_plan.timeline_sec - 10.0).abs() < 1e-6,
            "playhead must stop at last kept RAW end 10.0s, got {}",
            end_plan.timeline_sec
        );

        // PCM mix clamps safely
        let mixed = mix_pcm_buffers(&[(&[0.8, -0.8], 1.0), (&[0.5, -0.5], 1.0)], 2);
        assert_eq!(mixed, vec![1.0, -1.0]);
    }

    #[test]
    fn round20_master_clock_skips_head_mid_tail_trims_and_honors_speed_regions() {
        let mut doc = create_empty_document("r20_p", "Round 20 Playback", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(12.0),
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
            source_end_sec: Some(12.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 12.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        // Head cut [0, 1], mid cut [3, 5], tail cut [10, 12] -> kept spans: [1, 3] (2s) + [5, 10] (5s)
        doc.timeline.trim_ranges = vec![
            AxcutTrimRange {
                id: "tr_head".into(),
                asset_id: "a1".into(),
                clip_id: Some("c1".into()),
                start_sec: 0.0,
                end_sec: 1.0,
                reason: "head".into(),
                origin: RegionOrigin::User,
            },
            AxcutTrimRange {
                id: "tr_mid".into(),
                asset_id: "a1".into(),
                clip_id: Some("c1".into()),
                start_sec: 3.0,
                end_sec: 5.0,
                reason: "mid".into(),
                origin: RegionOrigin::User,
            },
            AxcutTrimRange {
                id: "tr_tail".into(),
                asset_id: "a1".into(),
                clip_id: Some("c1".into()),
                start_sec: 10.0,
                end_sec: 12.0,
                reason: "tail".into(),
                origin: RegionOrigin::User,
            },
        ];
        // 2x speed region over [6, 8] -> 2s RAW takes 1s wall-clock; total programme = 2 + 1 + 1 + 2 = 6s.
        doc.timeline.speed_ranges.push(AxcutRange {
            start_sec: 6.0,
            end_sec: 8.0,
            reason: "2.0x".into(),
        });

        assert!((raw_timeline_duration_sec(&doc) - 12.0).abs() < 1e-6);
        assert!((first_kept_raw_start_sec(&doc) - 1.0).abs() < 1e-6);
        assert!((last_kept_raw_end_sec(&doc) - 10.0).abs() < 1e-6);
        assert!((total_programme_duration_sec_for_doc(&doc) - 6.0).abs() < 1e-6);

        // Transport cannot show more than the exported duration. Mixer tracks
        // inside or beyond a trailing trim must still land past programme end.
        assert_eq!(transport_times(&doc, 0.0), (0.0, 6.0));
        assert_eq!(transport_times(&doc, 9.0), (5.0, 6.0));
        assert_eq!(transport_times(&doc, 11.0), (6.0, 6.0));
        assert_eq!(transport_times(&doc, 12.0), (6.0, 6.0));

        // Clickable transport clock readout (#1806): raw vs exported duration.
        let tl_ro = transport_clock_readout(&doc, 9.0, TransportClockMode::Timeline);
        assert_eq!(tl_ro.shown_current_sec, 9.0);
        assert_eq!(tl_ro.shown_total_sec, 12.0);
        assert_eq!(tl_ro.output_current_sec, 5.0);
        assert_eq!(tl_ro.output_total_sec, 6.0);
        let out_ro = transport_clock_readout(&doc, 9.0, tl_ro.mode.toggled());
        assert_eq!(out_ro.mode, TransportClockMode::Output);
        assert_eq!(out_ro.shown_current_sec, 5.0);
        assert_eq!(out_ro.shown_total_sec, 6.0);
        assert_eq!(out_ro.raw_current_sec, 9.0);
        assert_eq!(out_ro.raw_total_sec, 12.0);
        assert_eq!(project_doc_raw_to_programme_sec(&doc, 12.0), 8.0);
        let mut fast = doc.clone();
        fast.timeline.speed_ranges[0].reason = "16x".into();
        let elapsed = project_doc_raw_to_programme_sec(&fast, 7.0);
        assert_eq!(elapsed, 3.0625);
        assert_eq!(project_doc_programme_to_raw_sec(&fast, elapsed), 7.0);
        let mut removed = doc.clone();
        removed.timeline.trim_ranges[0].start_sec = 0.0;
        removed.timeline.trim_ranges[0].end_sec = 12.0;
        assert_eq!(transport_times(&removed, 12.0), (0.0, 0.0));

        // Seeking into the tail cut [10, 12] works when paused (v2.5.0 parity)
        let mut clock = MasterAvClock::default();
        clock.seek(11.0, &doc);
        assert!((clock.timeline_sec - 11.0).abs() < 1e-6);

        // Starting from 0.0 (head cut) jumps straight past 1.0 on the first tick
        clock.seek(0.0, &doc);
        clock.playing = true;
        clock.advance(0.5, &doc);
        assert!((clock.timeline_sec - 1.5).abs() < 1e-6);

        // Advancing 1.6s crosses mid cut [3, 5]: 1.5s left in [1,3] + 0.1s into [5,10] -> 5.1s
        clock.advance(1.6, &doc);
        assert!((clock.timeline_sec - 5.1).abs() < 1e-6);

        // Advancing 1.4s crosses [5.1..6.0] (0.9s @ 1x) + 0.5s @ 2x (= 1.0s RAW) -> 7.0s
        clock.advance(1.4, &doc);
        assert!((clock.timeline_sec - 7.0).abs() < 1e-6);

        // Advancing 3.0s reaches EOF at last kept end 10.0s (skipping tail cut [10, 12])
        clock.advance(3.0, &doc);
        assert!(!clock.playing);
        assert!((clock.timeline_sec - 10.0).abs() < 1e-6);

        // Hardware padding retreat never backs into mid cut [3, 5]
        let retreated = retreat_raw_by_programme_sec(&doc, 5.01, 0.03);
        assert!(
            (retreated - 2.98).abs() < 1e-6,
            "retreating 30ms before 5.01 must land at 2.98 (before cut), got {retreated}"
        );
        // Ceiling for heard=2.98 when written=5.01 stays capped at segment 1's end (3.0)
        let ceil = heard_ceiling_in_kept_span(&doc, 2.98, 5.01);
        assert!((ceil - 3.0).abs() < 1e-6);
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
            sound: None,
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

    #[test]
    fn resolve_audio_mix_honors_audio_gain_db_and_clamps_to_export_bounds() {
        let mut doc = create_empty_document("gain_db", "Gain Test", "2026-12-19T00:00:00Z");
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
        doc.audio_tracks.push(AxcutAudioTrack {
            id: "bgm".into(),
            track_id: None,
            start_ms: 0.0,
            end_ms: 10_000.0,
            clip_id: None,
            source_start_sec: Some(0.0),
            source_end_sec: Some(10.0),
            asset_id: "aud1".into(),
            kind: AudioTrackKind::Music,
            duration_sec: 10.0,
            offset_ms: 0,
            gain_db: 0.0,
            loop_enabled: false,
            loop_start_sec: None,
            fade_in_ms: 0,
            fade_out_ms: 0,
            muted: false,
            label: "BGM".into(),
            end_overflow_ms: None,
            origin: RegionOrigin::User,
            level_keys: Vec::new(),
        });

        doc.legacy_editor = Some(serde_json::json!({ "audioGainDb": -6.0 }));
        let quiet = resolve_audio_mix(&doc, 2.0, false);
        let want_quiet = 10.0_f32.powf(-6.0 / 20.0);
        assert!((quiet.primary_gain - want_quiet).abs() < 1e-4);
        assert!((quiet.tracks[0].gain - want_quiet).abs() < 1e-4);

        doc.legacy_editor = Some(serde_json::json!({ "audioGainDb": 99.0 }));
        let clamped = resolve_audio_mix(&doc, 2.0, false);
        let want_max = 10.0_f32.powf(12.0 / 20.0);
        assert!((clamped.primary_gain - want_max).abs() < 1e-4);
        assert!((clamped.tracks[0].gain - want_max).abs() < 1e-4);
    }
}
