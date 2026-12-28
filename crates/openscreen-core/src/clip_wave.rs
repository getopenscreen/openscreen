//! What each timeline card shows of its real sound, in two curves: the voice
//! (microphone, or the voice that replaced it) and the system sound. Added sounds
//! have theirs on their own pill. Estimated speech has its own guide in `narration::preview`.
use crate::audio_live::audible_narration;
use crate::document::{AxcutAsset, AxcutDocument};
use serde::Serialize;
use std::sync::Arc;

/// Peaks kept per second of a decoded file (5 ms blocks, matching PR #1715).
pub const PEAKS_PER_SEC: f64 = 200.;
/// Maximum peak blocks retained per asset (1 hour at full 200 blocks/s).
pub const MAX_PEAK_BLOCKS: usize = 720_000;
/// Screen pixels aimed for per waveform sample when zooming in (`#1715`).
pub const WAVE_PX_PER_SAMPLE: f64 = 4.0;
/// Maximum samples emitted per visible clip window to keep GPU/Cairo/Canvas draws bounded.
pub const MAX_VISIBLE_WAVE_SAMPLES: usize = 2048;

/// Active timeline viewport used to adapt waveform peak resolution to the current zoom (`#1715`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaveViewport {
    /// Current horizontal timeline scale in CSS/logical pixels per timeline second (`<= 0` = default).
    pub px_per_sec: f64,
    /// Left edge of the visible timeline window in raw seconds.
    pub visible_start_sec: f64,
    /// Right edge of the visible timeline window in raw seconds.
    pub visible_end_sec: f64,
}

impl Default for WaveViewport {
    fn default() -> Self {
        Self {
            px_per_sec: 0.0,
            visible_start_sec: 0.0,
            visible_end_sec: f64::INFINITY,
        }
    }
}

impl WaveViewport {
    /// Quantized power-of-two sample density (samples/sec) for `px_per_sec`, capped at `PEAKS_PER_SEC`.
    /// Returns `0.0` when unmeasured (`px_per_sec <= 0`), falling back to the legacy whole-clip density.
    pub fn samples_per_sec(self) -> f64 {
        if !self.px_per_sec.is_finite() || self.px_per_sec <= 0.0 {
            return 0.0;
        }
        let raw = (self.px_per_sec / WAVE_PX_PER_SAMPLE).max(0.25);
        2.0_f64.powf(raw.log2().ceil()).min(PEAKS_PER_SEC)
    }

    /// Quantized cache key so micro-pans inside the same snapped window reuse existing waves.
    pub fn cache_key(self) -> (u32, i64, i64) {
        let sps = self.samples_per_sec();
        if sps <= 0.0 || !self.visible_end_sec.is_finite() {
            return (0, 0, i64::MAX);
        }
        let vis_span = (self.visible_end_sec - self.visible_start_sec).max(0.1);
        let tile = (vis_span * 0.25).max(0.25);
        let lo = (self.visible_start_sec / tile).floor() as i64;
        let hi = (self.visible_end_sec / tile).ceil() as i64;
        ((sps * 100.0).round() as u32, lo, hi)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipWave {
    pub clip_id: String,
    /// The voice, evenly spread over `[start_frac..end_frac]` of the card, from 0 to 1. Never empty.
    pub levels: Vec<f32>,
    /// The system sound, on the same scale. Empty when there are none.
    pub others: Vec<f32>,
    /// Start fraction of the clip card covered by `levels` (`0.0` when unwindowed).
    #[serde(default)]
    pub start_frac: f32,
    /// End fraction of the clip card covered by `levels` (`1.0` when unwindowed).
    #[serde(default = "default_one_f32")]
    pub end_frac: f32,
    /// Effective peak resolution (samples per second) used to build `levels`.
    #[serde(default)]
    pub samples_per_sec: f32,
}

/// The peaks of one file. A take recorded before its sounds were kept apart, like
/// an imported video, only has its mix: it is all `voice`.
#[derive(Debug, Clone, Default)]
pub struct Sounds {
    pub voice: Option<Arc<[f32]>>,
    pub system: Option<Arc<[f32]>>,
}

fn peak_at_rate(file: &Option<Arc<[f32]>>, rate: f64, from_sec: f64, to_sec: f64) -> f32 {
    let index = |sec: f64| (sec.max(0.) * rate) as usize;
    let (from, to) = (index(from_sec), index(to_sec).max(index(from_sec) + 1));
    file.iter().flat_map(|p| p.iter().take(to).skip(from)).fold(0_f32, |a, b| a.max(*b))
}

fn asset_peak_rate(asset: Option<&AxcutAsset>, peaks: &Option<Arc<[f32]>>) -> f64 {
    if let (Some(a), Some(p)) = (asset, peaks) {
        if let Some(dur) = a.duration_sec.filter(|d| d.is_finite() && *d > 0.0) {
            if !p.is_empty() && p.len() >= MAX_PEAK_BLOCKS {
                return (p.len() as f64) / dur;
            }
        }
    }
    PEAKS_PER_SEC
}

/// Compute the visible sub-range `(win_start_offset, win_end_offset, sample_count)` within a
/// card of `duration` starting at `tl_start` for `viewport` (`#1715`).
fn wave_slice_for_card(
    tl_start: f64,
    duration: f64,
    viewport: WaveViewport,
) -> (f64, f64, usize, f64) {
    let target_sps = viewport.samples_per_sec();
    if target_sps <= 0.0 {
        let count = ((duration * 8.).round() as usize).clamp(20, 400);
        let eff_sps = count as f64 / duration.max(1e-6);
        return (0.0, duration, count, eff_sps);
    }
    let gutter_sec = (24.0 / viewport.px_per_sec).max(0.05);
    let vis_lo = (viewport.visible_start_sec - gutter_sec - tl_start).clamp(0.0, duration);
    let vis_hi = if viewport.visible_end_sec.is_finite() {
        (viewport.visible_end_sec + gutter_sec - tl_start).clamp(0.0, duration)
    } else {
        duration
    };
    let (lo, hi) = if vis_hi > vis_lo + 1e-4 {
        // Snap outward slightly so dragging/panning does not jitter endpoints every pixel.
        let snap = (16.0 / target_sps).min(duration * 0.1);
        if snap > 1e-6 {
            (
                ((vis_lo / snap).floor() * snap).clamp(0.0, duration),
                ((vis_hi / snap).ceil() * snap).clamp(0.0, duration),
            )
        } else {
            (vis_lo, vis_hi)
        }
    } else {
        // Off-screen card: keep a tiny fallback slice so its clip entry remains present.
        (0.0, duration)
    };
    let span = (hi - lo).max(1e-6);
    let desired = (span * target_sps).ceil() as usize;
    let count = if vis_hi <= vis_lo + 1e-4 {
        20
    } else {
        desired.clamp(20, MAX_VISIBLE_WAVE_SAMPLES)
    };
    let eff_sps = count as f64 / span;
    (lo, hi, count, eff_sps)
}

/// The loudest moment of the timeline is full scale. False when nothing is heard.
fn level(waves: &mut [ClipWave], of: fn(&mut ClipWave) -> &mut Vec<f32>) -> bool {
    let crest = waves.iter_mut().flat_map(|w| of(w).iter()).fold(0_f32, |a, b| a.max(*b));
    if crest > 1e-4 {
        waves.iter_mut().flat_map(of).for_each(|v| *v = (*v / crest).min(1.));
    }
    crest > 1e-4
}

/// `peaks` returns a file's peaks from its start, or nothing without audio.
/// Quiet sounds stay legible: each curve has its own full scale. The level lines are not
/// in it, see [`crate::level_lane::LevelLane::wave`].
pub fn clip_waves(
    doc: &AxcutDocument,
    peaks: impl FnMut(&AxcutAsset) -> Sounds,
) -> Vec<ClipWave> {
    clip_waves_for_viewport(doc, WaveViewport::default(), peaks)
}

/// Zoom-aware variant of [`clip_waves`] (`#1715`): adapts peak resolution to `viewport.px_per_sec`
/// and samples only the visible slice of each clip so word boundaries stay crisp at deep zooms.
pub fn clip_waves_for_viewport(
    doc: &AxcutDocument,
    viewport: WaveViewport,
    mut peaks: impl FnMut(&AxcutAsset) -> Sounds,
) -> Vec<ClipWave> {
    let mut of = |id: &str| {
        let asset = doc.assets.iter().find(|a| a.id == id);
        let sounds = asset.map(&mut peaks).unwrap_or_default();
        (asset, sounds)
    };
    // Text still waiting for its voice has the dotted guide to itself.
    let guide = crate::narration::speech_preview(doc);
    let mut waves = Vec::new();
    for clip in &doc.timeline.clips {
        let duration = clip.timeline_end_sec - clip.timeline_start_sec;
        if !duration.is_finite() || duration <= 0. {
            continue;
        }
        let (rec_asset, recorded) = of(&clip.asset_id);
        let voice_rate = asset_peak_rate(rec_asset, &recorded.voice);
        let sys_rate = asset_peak_rate(rec_asset, &recorded.system);
        let voices: Vec<_> = audible_narration(doc, None)
            .filter(|(t, _)| t.clip_id.as_deref() == Some(clip.id.as_str()))
            .map(|(t, w)| {
                let (va, vs) = of(&t.asset_id);
                let vr = asset_peak_rate(va, &vs.voice);
                (w, vs.voice, vr)
            })
            .collect();
        let (win_lo, win_hi, count, eff_sps) =
            wave_slice_for_card(clip.timeline_start_sec, duration, viewport);
        let span = (win_hi - win_lo).max(1e-6);
        let step = span / count as f64;
        let (levels, others): (Vec<f32>, Vec<f32>) = (0..count)
            .map(|i| {
                let at = clip.timeline_start_sec + win_lo + (i as f64 + 0.5) * step;
                let around = |file: &Option<Arc<[f32]>>, rate: f64, sec: f64| {
                    peak_at_rate(file, rate, sec - step * 0.5, sec + step * 0.5)
                };
                let voice = voices
                    .iter()
                    .find(|(w, _, _)| w.raw.start_sec <= at && at < w.raw.end_sec);
                let muted = doc
                    .timeline
                    .mute_ranges
                    .iter()
                    .any(|m| m.start_sec <= at && at < m.end_sec);
                let source = clip.source_start_sec + at - clip.timeline_start_sec;
                let waiting = guide
                    .get(guide.partition_point(|s| s.end_sec <= at))
                    .is_some_and(|s| s.start_sec <= at);
                let spoken = match voice {
                    _ if waiting => 0.,
                    Some((w, file, rate)) => {
                        around(file, *rate, w.wav_offset_sec + at - w.raw.start_sec)
                    }
                    None if muted => 0.,
                    None => around(&recorded.voice, voice_rate, source),
                };
                (spoken, around(&recorded.system, sys_rate, source))
            })
            .unzip();
        let silent = recorded.voice.is_none()
            && recorded.system.is_none()
            && voices.iter().all(|(_, p, _)| p.is_none());
        if silent && others.iter().all(|v| *v <= 1e-4) {
            continue;
        }
        waves.push(ClipWave {
            clip_id: clip.id.clone(),
            levels,
            others,
            start_frac: (win_lo / duration).clamp(0.0, 1.0) as f32,
            end_frac: (win_hi / duration).clamp(0.0, 1.0) as f32,
            samples_per_sec: eff_sps as f32,
        });
    }
    let spoken = level(&mut waves, |w| &mut w.levels);
    if !level(&mut waves, |w| &mut w.others) {
        if !spoken {
            return Vec::new();
        }
        waves.iter_mut().for_each(|w| w.others.clear());
    }
    waves
}

/// The curve of each added sound over its pill, under the id of its track. Each has its own
/// full scale, whatever part of the file is heard.
pub fn added_waves(doc: &AxcutDocument, peaks: impl FnMut(&AxcutAsset) -> Sounds) -> Vec<ClipWave> {
    added_waves_for_viewport(doc, WaveViewport::default(), peaks)
}

/// Zoom-aware variant of [`added_waves`] (`#1715`).
pub fn added_waves_for_viewport(
    doc: &AxcutDocument,
    viewport: WaveViewport,
    mut peaks: impl FnMut(&AxcutAsset) -> Sounds,
) -> Vec<ClipWave> {
    doc.audio_tracks
        .iter()
        .filter(|t| !crate::audio_live::is_narration(t))
        .filter_map(|track| {
            let duration = (track.end_ms - track.start_ms) / 1000.;
            let asset = doc.assets.iter().find(|a| a.id == track.asset_id)?;
            let file = peaks(asset).voice?;
            let crest = file.iter().fold(0_f32, |a, b| a.max(*b));
            if !duration.is_finite() || duration <= 0. || crest <= 1e-4 {
                return None;
            }
            let rate = asset_peak_rate(Some(asset), &Some(file.clone()));
            let (win_lo, win_hi, count, eff_sps) =
                wave_slice_for_card(track.start_ms / 1000.0, duration, viewport);
            let span = (win_hi - win_lo).max(1e-6);
            let step = span / count as f64;
            let file = Some(file);
            let levels = (0..count)
                .map(|i| {
                    let offset = win_lo + i as f64 * step;
                    crate::clip_sound::track_source_at(track, duration, offset)
                        .map_or(0., |sec| (peak_at_rate(&file, rate, sec, sec + step) / crest).min(1.))
                })
                .collect();
            Some(ClipWave {
                clip_id: track.id.clone(),
                levels,
                others: Vec::new(),
                start_frac: (win_lo / duration).clamp(0.0, 1.0) as f32,
                end_frac: (win_hi / duration).clamp(0.0, 1.0) as f32,
                samples_per_sec: eff_sps as f32,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_shows_its_own_source_and_the_voice_that_replaced_it() {
        let doc: AxcutDocument = serde_json::from_value(serde_json::json!({
            "schemaVersion": 9,
            "project": {"id":"p","title":"t","createdAt":"","updatedAt":""},
            "assets": [
                {"id":"rec","kind":"video","label":"","originalPath":"rec"},
                {"id":"voice","kind":"audio","label":"","originalPath":"voice"}
            ],
            "transcripts": [],
            "timeline": {"clips":[
                {"id":"a","assetId":"rec","sourceStartSec":2.0,"sourceEndSec":4.0,"timelineStartSec":0.0,"timelineEndSec":2.0,"wordRefs":[],"origin":"user","reason":""},
                {"id":"b","assetId":"rec","sourceStartSec":0.0,"sourceEndSec":2.0,"timelineStartSec":2.0,"timelineEndSec":4.0,"wordRefs":[],"origin":"user","reason":""}
            ]},
            "audioTracks": [{"id":"v","assetId":"voice","kind":"voiceover","trackId":"narration.generated","clipId":"b",
                "startMs":3000.0,"endMs":4000.0,"sourceStartSec":1.0,"sourceEndSec":2.0,"offsetMs":0,"durationSec":1.0}]
        })).unwrap();
        // The recording only speaks during its first second.
        let waves = clip_waves(&doc, |a| {
            Sounds {
                voice: Some(if a.id == "rec" { [[0.4; 200], [0.; 200], [0.; 200], [0.; 200]].concat() } else { vec![0.8; 200] }.into()),
                system: None,
            }
        });
        assert_eq!(waves.len(), 2);
        assert!(waves[0].levels.iter().all(|v| *v == 0.));
        let b = &waves[1].levels;
        assert!(b[..9].iter().all(|v| (*v - 0.5).abs() < 1e-6), "{b:?}");
        assert!(b[11..].iter().all(|v| *v == 1.), "{b:?}");
        assert!(waves.iter().all(|w| w.others.is_empty()));
        assert!(clip_waves(&doc, |_| Sounds::default()).is_empty());
    }

    #[test]
    fn only_the_system_sound_of_the_take_has_the_second_curve() {
        let doc: AxcutDocument = serde_json::from_value(serde_json::json!({
            "schemaVersion": 9,
            "project": {"id":"p","title":"t","createdAt":"","updatedAt":""},
            "assets": [
                {"id":"rec","kind":"video","label":"","originalPath":"rec","durationSec":4.0},
                {"id":"voice","kind":"audio","label":"","originalPath":"voice","durationSec":1.0},
                {"id":"song","kind":"audio","label":"","originalPath":"song","durationSec":1.0}
            ],
            "transcripts": [],
            "timeline": {"clips":[
                {"id":"a","assetId":"rec","sourceStartSec":0.0,"sourceEndSec":4.0,"timelineStartSec":0.0,"timelineEndSec":4.0,"wordRefs":[],"origin":"user","reason":""}
            ]},
            "audioTracks": [
                {"id":"v","assetId":"voice","kind":"voiceover","trackId":"narration.generated","clipId":"a",
                    "startMs":1000.0,"endMs":2000.0,"sourceStartSec":1.0,"sourceEndSec":2.0,"offsetMs":0,"durationSec":1.0},
                {"id":"m","assetId":"song","kind":"music","startMs":3000.0,"endMs":4000.0,
                    "sourceStartSec":0.0,"sourceEndSec":1.0,"offsetMs":0,"durationSec":1.0,"gainDb":0.0}
            ]
        })).unwrap();
        // The take holds a quiet microphone and a system sound that stops after 3 s.
        let waves = clip_waves(&doc, |a| match a.id.as_str() {
            "rec" => Sounds { voice: Some(vec![0.2; 800].into()), system: Some(vec![0.5; 600].into()) },
            "voice" => Sounds { voice: Some(vec![0.4; 200].into()), system: None },
            _ => Sounds { voice: Some(vec![1.; 200].into()), system: None },
        });
        let near = |v: &[f32], want: f32| assert!(v.iter().all(|x| (x - want).abs() < 1e-4), "{want}: {v:?}");
        let (voice, others) = (&waves[0].levels, &waves[0].others);
        assert_eq!((voice.len(), others.len()), (32, 32));
        near(&voice[1..7], 0.5);
        near(&voice[9..15], 1.);
        // The generated voice replaces the voice, the system sound plays on under it.
        near(&others[1..7], 1.);
        near(&others[9..15], 1.);
        near(&others[17..23], 1.);
        near(&others[25..31], 0.);
    }

    #[test]
    fn an_added_sound_shows_the_part_that_its_pill_plays() {
        let mut doc: AxcutDocument = serde_json::from_value(serde_json::json!({
            "schemaVersion": 9,
            "project": {"id":"p","title":"t","createdAt":"","updatedAt":""},
            "assets": [{"id":"song","kind":"audio","label":"","originalPath":"song","durationSec":2.0}],
            "transcripts": [],
            "timeline": {"clips":[]},
            "audioTracks": [{"id":"m","assetId":"song","kind":"music","startMs":5000.0,"endMs":7000.0,
                "offsetMs":1000,"durationSec":2.0}]
        })).unwrap();
        // Quiet, then loud.
        let song = |_: &AxcutAsset| Sounds { voice: Some([[0.1; 200], [0.4; 200]].concat().into()), system: None };
        let wave = &added_waves(&doc, song)[0];
        assert_eq!(wave.clip_id, "m");
        let half = wave.levels.len() / 2;
        assert!(wave.levels[..half].iter().all(|v| *v == 1.), "{:?}", wave.levels);
        assert!(wave.levels[half..].iter().all(|v| *v == 0.), "{:?}", wave.levels);
        // As heard: a loop goes back to where the sound began, also in the second half of a cut.
        doc.audio_tracks[0].loop_enabled = true;
        assert!(added_waves(&doc, song)[0].levels.iter().all(|v| *v == 1.));
        doc.audio_tracks[0].loop_start_sec = Some(0.);
        let wave = &added_waves(&doc, song)[0];
        assert!(wave.levels[half + 1..].iter().all(|v| (*v - 0.25).abs() < 1e-6), "{:?}", wave.levels);
    }

    #[test]
    fn zooming_in_increases_waveform_peak_resolution_on_long_clips() {
        // 300 s (5 minute) clip with a brief 80 ms pause between two words at 150.00..150.08 s.
        let doc: AxcutDocument = serde_json::from_value(serde_json::json!({
            "schemaVersion": 9,
            "project": {"id":"p","title":"t","createdAt":"","updatedAt":""},
            "assets": [{"id":"rec","kind":"video","label":"","originalPath":"rec","durationSec":300.0}],
            "transcripts": [],
            "timeline": {"clips":[
                {"id":"c1","assetId":"rec","sourceStartSec":0.0,"sourceEndSec":300.0,"timelineStartSec":0.0,"timelineEndSec":300.0,"wordRefs":[],"origin":"user","reason":""}
            ]}
        })).unwrap();
        let mut peaks = vec![0.8_f32; 300 * 200];
        // 80 ms pause at 150.00..150.08 s (blocks 30_000..30_016)
        for slot in &mut peaks[30_000..30_016] {
            *slot = 0.0;
        }
        let peaks: Arc<[f32]> = peaks.into();
        let provider = |_: &AxcutAsset| Sounds { voice: Some(peaks.clone()), system: None };

        // Zoomed out: 3 px/sec (900px panel shows all 300s) -> coarse resolution (~1.3 samples/sec)
        let zoomed_out = clip_waves_for_viewport(
            &doc,
            WaveViewport { px_per_sec: 3.0, visible_start_sec: 0.0, visible_end_sec: 300.0 },
            provider,
        );
        // Zoomed in: 256 px/sec (900px panel shows ~3.5s around 148..152s) -> 64 samples/sec!
        let zoomed_in = clip_waves_for_viewport(
            &doc,
            WaveViewport { px_per_sec: 256.0, visible_start_sec: 148.5, visible_end_sec: 152.0 },
            provider,
        );
        assert!(zoomed_in[0].samples_per_sec > zoomed_out[0].samples_per_sec * 10.0);
        assert!(zoomed_in[0].start_frac > 0.45 && zoomed_in[0].end_frac < 0.55);
        // The 80 ms pause is invisible when zoomed out, but clearly drops to 0 when zoomed in!
        assert!(zoomed_out[0].levels.iter().all(|&v| v > 0.5));
        assert!(zoomed_in[0].levels.iter().any(|&v| v < 0.01));
    }
}
