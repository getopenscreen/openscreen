//! Pure-Rust adaptive audio silence detector and silence-cut planner (PR #1721).
//!
//! Uses per-recording RMS loudness percentiles over 20 ms windows so pauses over real
//! microphone room tone (-50..-40 dBFS) as well as digital-zero gaps (-inf dBFS) are
//! detected reliably without requiring Whisper transcription.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::document::{AxcutAsset, AxcutClip, AxcutDocument, AxcutTrimRange, RegionOrigin};
use crate::store::next_unique_id;
use crate::timeline::{subtract_interval, trim_applies_to_clip, Interval};

/// Minimum silent stretch length (seconds). Shorter gaps are natural breaths between words.
pub const MIN_SILENCE_SEC: f64 = 0.5;
/// Breathing air kept beside speech on each side of a detected silence (seconds).
pub const SILENCE_AIR_SEC: f64 = 0.15;
/// Shortest cut worth inserting after padding and subtracting existing trims (seconds).
pub const MIN_SILENCE_CUT_SEC: f64 = 0.20;
/// Data marker stored on `AxcutTrimRange::reason`.
pub const SILENCE_CUT_REASON: &str = "silence";

const WINDOW_SEC: f64 = 0.02;
const DIGITAL_SILENCE_DB: f64 = -90.0;
const FLOOR_PERCENTILE: f64 = 0.05;
const LOUD_PERCENTILE: f64 = 0.99;
const MIN_SPREAD_DB: f64 = 15.0;
const MIN_MARGIN_DB: f64 = 6.0;
const MAX_MARGIN_DB: f64 = 10.0;
const MARGIN_FRACTION: f64 = 0.25;
const FALLBACK_FPS: f64 = 30.0;
const EPS: f64 = 1e-6;

/// One silent stretch in source seconds (unpadded).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SilentStretch {
    pub start_sec: f64,
    pub end_sec: f64,
}

/// All silent stretches detected across one audio file, plus its decoded duration.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedSilences {
    pub silences: Vec<SilentStretch>,
    pub duration_sec: f64,
}

/// One clip-scoped silence trim ready to apply atomically via `DocumentCommand`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSilenceCut {
    pub asset_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_id: Option<String>,
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default = "default_silence_reason")]
    pub reason: String,
}

fn default_silence_reason() -> String {
    SILENCE_CUT_REASON.to_owned()
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let idx = ((p * sorted.len() as f64).floor() as usize).min(sorted.len().saturating_sub(1));
    sorted[idx]
}

/// Streaming O(windows) adaptive silence detector accepting mono or multi-channel chunks
/// at any sample rate.
#[derive(Debug, Clone)]
pub struct SilenceDetector {
    sample_rate: u32,
    window_samples: usize,
    min_silence_samples: usize,
    levels: Vec<f64>,
    sum_squares: f64,
    filled: usize,
    samples: usize,
}

impl SilenceDetector {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(1);
        let window_samples = ((sr as f64) * WINDOW_SEC).round().max(1.0) as usize;
        let min_silence_samples = ((sr as f64) * MIN_SILENCE_SEC).round().max(1.0) as usize;
        Self {
            sample_rate: sr,
            window_samples,
            min_silence_samples,
            levels: Vec::with_capacity(4096),
            sum_squares: 0.0,
            filled: 0,
            samples: 0,
        }
    }

    /// Feed mono normalized PCM samples (`-1.0..=1.0`).
    pub fn push_mono(&mut self, chunk: &[f32]) {
        let mut at = 0;
        while at < chunk.len() {
            let take = (chunk.len() - at).min(self.window_samples - self.filled);
            let mut sum = self.sum_squares;
            for &v in &chunk[at..at + take] {
                let s = if v.is_finite() { f64::from(v) } else { 0.0 };
                sum += s * s;
            }
            self.sum_squares = sum;
            self.filled += take;
            self.samples += take;
            at += take;
            if self.filled == self.window_samples {
                self.close_window();
            }
        }
    }

    /// Feed planar multi-channel normalized PCM buffers (averaged to mono per frame).
    pub fn push_planar(&mut self, channels: &[Vec<f32>]) {
        let frames = channels.iter().map(Vec::len).max().unwrap_or(0);
        if frames == 0 {
            return;
        }
        let ch_count = channels.len().max(1) as f64;
        let mut at = 0;
        while at < frames {
            let take = (frames - at).min(self.window_samples - self.filled);
            let mut sum = self.sum_squares;
            for i in at..at + take {
                let mut acc = 0.0_f64;
                for ch in channels {
                    let v = ch.get(i).copied().unwrap_or(0.0);
                    if v.is_finite() {
                        acc += f64::from(v);
                    }
                }
                let mono = acc / ch_count;
                sum += mono * mono;
            }
            self.sum_squares = sum;
            self.filled += take;
            self.samples += take;
            at += take;
            if self.filled == self.window_samples {
                self.close_window();
            }
        }
    }

    fn close_window(&mut self) {
        if self.filled == 0 {
            return;
        }
        let mean_square = self.sum_squares / (self.filled as f64);
        let db = if mean_square > 0.0 {
            10.0 * mean_square.log10()
        } else {
            f64::NEG_INFINITY
        };
        self.levels.push(db);
        self.sum_squares = 0.0;
        self.filled = 0;
    }

    /// Finalize detection. Safe to call more than once.
    pub fn finish(&mut self) -> DetectedSilences {
        if self.filled * 2 >= self.window_samples {
            self.close_window();
        }
        let sr = self.sample_rate as f64;
        let duration_sec = (self.samples as f64) / sr;
        let mut audible: Vec<f64> = self
            .levels
            .iter()
            .copied()
            .filter(|&db| db >= DIGITAL_SILENCE_DB)
            .collect();
        if audible.is_empty() {
            return DetectedSilences {
                silences: Vec::new(),
                duration_sec,
            };
        }
        audible.sort_by(f64::total_cmp);
        let floor = percentile(&audible, FLOOR_PERCENTILE);
        let loud = percentile(&audible, LOUD_PERCENTILE);
        let threshold = if loud - floor >= MIN_SPREAD_DB {
            floor + (MARGIN_FRACTION * (loud - floor)).clamp(MIN_MARGIN_DB, MAX_MARGIN_DB)
        } else {
            DIGITAL_SILENCE_DB
        };

        let mut silences = Vec::new();
        let mut run_start: Option<usize> = None;
        let n_windows = self.levels.len();
        for w in 0..=n_windows {
            if w < n_windows && (self.levels[w].is_nan() || self.levels[w] < threshold) {
                if run_start.is_none() {
                    run_start = Some(w);
                }
                continue;
            }
            let Some(start_w) = run_start.take() else {
                continue;
            };
            let start_sample = start_w * self.window_samples;
            let end_sample = if w == n_windows {
                self.samples
            } else {
                w * self.window_samples
            };
            if end_sample.saturating_sub(start_sample) >= self.min_silence_samples {
                silences.push(SilentStretch {
                    start_sec: (start_sample as f64) / sr,
                    end_sec: (end_sample as f64) / sr,
                });
            }
        }
        DetectedSilences {
            silences,
            duration_sec,
        }
    }
}

/// Prevent a 1-frame flash between `cut` and neighbouring trims on the same clip.
pub fn merge_close_cuts(cut: Interval, neighbours: &[Interval], fps: Option<f64>) -> Interval {
    let effective_fps = fps.filter(|f| f.is_finite() && *f > 0.0).unwrap_or(FALLBACK_FPS);
    let snap = (1.5 / effective_fps).max(0.02);
    let mut start_sec = cut.start_sec;
    let mut end_sec = cut.end_sec;
    for nb in neighbours {
        if nb.end_sec <= start_sec && start_sec - nb.end_sec <= snap {
            start_sec = nb.end_sec;
        }
        if nb.start_sec >= end_sec && nb.start_sec - end_sec <= snap {
            end_sec = nb.start_sec;
        }
    }
    Interval { start_sec, end_sec }
}

fn with_air(silence: SilentStretch, file_duration_sec: f64) -> Interval {
    let at_file_start = silence.start_sec <= WINDOW_SEC + EPS;
    let at_file_end =
        file_duration_sec > 0.0 && (file_duration_sec - silence.end_sec).abs() <= WINDOW_SEC + EPS;
    Interval {
        start_sec: if at_file_start {
            silence.start_sec
        } else {
            silence.start_sec + SILENCE_AIR_SEC
        },
        end_sec: if at_file_end {
            silence.end_sec
        } else {
            silence.end_sec - SILENCE_AIR_SEC
        },
    }
}

fn cuts_for_clip(
    clip: &AxcutClip,
    asset: Option<&AxcutAsset>,
    existing: &[Interval],
    detected: &DetectedSilences,
) -> Vec<Interval> {
    let fps = asset.and_then(|a| a.video.as_ref()).map(|v| v.fps);
    let clip_start = clip.source_start_sec;
    let clip_end = clip.resolved_source_end_sec();
    if clip_end - clip_start <= EPS {
        return Vec::new();
    }

    let mut pieces = Vec::new();
    for &silence in &detected.silences {
        let padded = with_air(silence, detected.duration_sec);
        let start_sec = padded.start_sec.max(clip_start);
        let end_sec = padded.end_sec.min(clip_end);
        if end_sec > start_sec {
            pieces.push(Interval { start_sec, end_sec });
        }
    }

    for &cut in existing {
        pieces = subtract_interval(&pieces, cut);
    }
    pieces.retain(|p| p.end_sec - p.start_sec >= MIN_SILENCE_CUT_SEC - EPS);
    pieces.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));

    let mut neighbours = Vec::with_capacity(existing.len() + pieces.len() + 2);
    neighbours.push(Interval {
        start_sec: clip_start - 1.0,
        end_sec: clip_start,
    });
    neighbours.push(Interval {
        start_sec: clip_end,
        end_sec: clip_end + 1.0,
    });
    neighbours.extend_from_slice(existing);

    let mut placed = Vec::with_capacity(pieces.len());
    for piece in pieces {
        let mut all_nb = neighbours.clone();
        all_nb.extend_from_slice(&placed);
        let snapped = merge_close_cuts(piece, &all_nb, fps);
        let clamped = Interval {
            start_sec: snapped.start_sec.max(clip_start),
            end_sec: snapped.end_sec.min(clip_end),
        };
        if clamped.end_sec > clamped.start_sec + EPS {
            placed.push(clamped);
        }
    }

    // Never empty a clip completely: keep at least 2 frames.
    let mut kept = vec![Interval {
        start_sec: clip_start,
        end_sec: clip_end,
    }];
    for &cut in existing.iter().chain(placed.iter()) {
        kept = subtract_interval(&kept, cut);
    }
    let kept_sec: f64 = kept.iter().map(|s| s.end_sec - s.start_sec).sum();
    let effective_fps = fps.filter(|f| f.is_finite() && *f > 0.0).unwrap_or(FALLBACK_FPS);
    let min_kept_sec = 2.0 / effective_fps;
    if kept_sec < min_kept_sec - EPS {
        return Vec::new();
    }
    placed
}

/// Convert per-asset detected silences into clip-scoped cuts for `doc`, subtracting
/// existing trims, keeping breathing air, snapping close cuts, and never emptying any clip.
pub fn silence_cuts_for_document(
    doc: &AxcutDocument,
    silences_by_asset: &HashMap<String, DetectedSilences>,
) -> Vec<AudioSilenceCut> {
    let mut out = Vec::new();
    for clip in &doc.timeline.clips {
        let Some(detected) = silences_by_asset.get(&clip.asset_id) else {
            continue;
        };
        let asset = doc.assets.iter().find(|a| a.id == clip.asset_id);
        let existing: Vec<Interval> = doc
            .timeline
            .trim_ranges
            .iter()
            .filter(|trim| trim_applies_to_clip(trim, clip))
            .map(|trim| Interval {
                start_sec: trim.start_sec,
                end_sec: trim.end_sec,
            })
            .collect();
        for cut in cuts_for_clip(clip, asset, &existing, detected) {
            out.push(AudioSilenceCut {
                asset_id: clip.asset_id.clone(),
                clip_id: Some(clip.id.clone()),
                start_sec: cut.start_sec,
                end_sec: cut.end_sec,
                reason: SILENCE_CUT_REASON.to_owned(),
            });
        }
    }
    out
}

/// Total source seconds removed by `cuts`.
pub fn total_cut_seconds(cuts: &[AudioSilenceCut]) -> f64 {
    cuts.iter()
        .map(|c| (c.end_sec - c.start_sec).max(0.0))
        .sum()
}

/// Convert `AudioSilenceCut` items into `AxcutTrimRange` rows.
pub fn silence_cuts_to_trim_ranges(cuts: &[AudioSilenceCut]) -> Vec<AxcutTrimRange> {
    cuts.iter()
        .filter(|c| c.start_sec.is_finite() && c.end_sec.is_finite() && c.end_sec > c.start_sec)
        .map(|c| AxcutTrimRange {
            id: next_unique_id("trim"),
            asset_id: c.asset_id.clone(),
            clip_id: c.clip_id.clone(),
            start_sec: c.start_sec.max(0.0),
            end_sec: c.end_sec,
            reason: if c.reason.is_empty() {
                SILENCE_CUT_REASON.to_owned()
            } else {
                c.reason.clone()
            },
            origin: RegionOrigin::User,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{create_empty_document, AssetKind, AxcutAssetVideo};

    const SR: u32 = 16_000;

    struct Lcg(u32);
    impl Lcg {
        fn next_f64(&mut self) -> f64 {
            self.0 = self.0.wrapping_add(0x6d2b79f5);
            let mut t = (self.0 ^ (self.0 >> 15)).wrapping_mul(1 | self.0);
            t = (t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t))) ^ t;
            f64::from(t ^ (t >> 14)) / 4294967296.0
        }
    }

    fn amp(db: f64) -> f64 {
        10_f64.powf(db / 20.0)
    }

    fn make_word(samples: usize, rng: &mut Lcg, level_db: f64) -> Vec<f32> {
        let f0 = 110.0 + rng.next_f64() * 110.0;
        let syl_hz = 4.0 + rng.next_f64() * 2.0;
        let edge = 0.01 * SR as f64;
        let mut out = vec![0.0_f64; samples];
        let mut sum_sq = 0.0;
        for (i, slot) in out.iter_mut().enumerate() {
            let t = i as f64 / SR as f64;
            let mut v = 0.0;
            for k in 1..=4 {
                v += (std::f64::consts::TAU * k as f64 * f0 * t).sin() / k as f64;
            }
            let swell = 0.65 + 0.35 * (std::f64::consts::TAU * syl_hz * t).sin();
            let ramp = (i as f64 / edge)
                .min((samples.saturating_sub(1 + i)) as f64 / edge)
                .min(1.0);
            let val = v * swell * 0.5 * (1.0 - (std::f64::consts::PI * ramp).cos());
            *slot = val;
            sum_sq += val * val;
        }
        let scale = amp(level_db) / (sum_sq / samples.max(1) as f64).sqrt().max(1e-12);
        out.into_iter().map(|v| (v * scale) as f32).collect()
    }

    fn make_speech(seconds: f64, rng: &mut Lcg, level_db: f64) -> Vec<f32> {
        let total = (seconds * SR as f64).round() as usize;
        let mut out = vec![0.0_f32; total];
        let mut at = 0;
        while at < total {
            let mut len = ((0.15 + rng.next_f64() * 0.25) * SR as f64).round() as usize;
            let breath = ((0.06 + rng.next_f64() * 0.19) * SR as f64).round() as usize;
            if total.saturating_sub(at + len) < (0.4 * SR as f64) as usize {
                len = total - at;
            }
            let w = make_word(len, rng, level_db);
            out[at..at + len].copy_from_slice(&w);
            at += len + breath;
        }
        out
    }

    fn add_room_tone(pcm: &mut [f32], db: f64, rng: &mut Lcg) {
        let sigma = amp(db);
        for s in pcm.iter_mut() {
            let u1 = (1.0 - rng.next_f64()).max(1e-12);
            let u2 = rng.next_f64();
            let noise = sigma * (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos();
            *s += noise as f32;
        }
    }

    enum Part {
        Speech(f64),
        Gap(f64),
    }

    fn render_signal(parts: &[Part], room_tone_db: Option<f64>) -> (Vec<f32>, Vec<SilentStretch>) {
        let mut rng = Lcg(1);
        let mut pcm = Vec::new();
        let mut gaps = Vec::new();
        for part in parts {
            match *part {
                Part::Speech(sec) => pcm.extend(make_speech(sec, &mut rng, -20.0)),
                Part::Gap(sec) => {
                    let start = pcm.len() as f64 / SR as f64;
                    let n = (sec * SR as f64).round() as usize;
                    pcm.resize(pcm.len() + n, 0.0);
                    let end = pcm.len() as f64 / SR as f64;
                    gaps.push(SilentStretch {
                        start_sec: start,
                        end_sec: end,
                    });
                }
            }
        }
        if let Some(db) = room_tone_db {
            add_room_tone(&mut pcm, db, &mut rng);
        }
        (pcm, gaps)
    }

    fn detect(pcm: &[f32], chunks: &[usize]) -> DetectedSilences {
        let mut det = SilenceDetector::new(SR);
        let mut at = 0;
        let mut i = 0;
        while at < pcm.len() {
            let sz = chunks[i % chunks.len()].max(1);
            let end = (at + sz).min(pcm.len());
            det.push_mono(&pcm[at..end]);
            at = end;
            i += 1;
        }
        det.finish()
    }

    #[test]
    fn finds_pauses_over_room_tone_and_is_chunk_invariant() {
        for room_db in [-50.0, -42.0] {
            let (pcm, gaps) = render_signal(
                &[
                    Part::Speech(3.0137),
                    Part::Gap(0.8),
                    Part::Speech(2.9),
                    Part::Gap(2.0),
                    Part::Speech(3.31),
                    Part::Gap(5.0),
                    Part::Speech(2.5),
                ],
                Some(room_db),
            );
            let whole = detect(&pcm, &[pcm.len()]);
            assert_eq!(whole.silences.len(), gaps.len(), "room_db={room_db}");
            for (got, want) in whole.silences.iter().zip(&gaps) {
                assert!((got.start_sec - want.start_sec).abs() <= WINDOW_SEC + 1e-6);
                assert!((got.end_sec - want.end_sec).abs() <= WINDOW_SEC + 1e-6);
            }
            let odd = detect(&pcm, &[1, 7, 319, 321, 1000, 4097]);
            assert_eq!(odd, whole);
        }
    }

    #[test]
    fn ignores_breaths_and_all_silent_or_steady_audio_and_finds_digital_zeros() {
        let (breath_pcm, _) = render_signal(
            &[Part::Speech(4.0), Part::Gap(0.3), Part::Speech(4.0)],
            Some(-45.0),
        );
        assert!(detect(&breath_pcm, &[breath_pcm.len()]).silences.is_empty());

        let (zero_pcm, zero_gaps) = render_signal(
            &[Part::Speech(3.0), Part::Gap(0.8), Part::Speech(3.0)],
            None,
        );
        let found = detect(&zero_pcm, &[zero_pcm.len()]);
        assert_eq!(found.silences.len(), zero_gaps.len());

        // All-silence and room-tone-only yield nothing (never cut entire clip).
        let zeros = vec![0.0_f32; 5 * SR as usize];
        assert!(detect(&zeros, &[zeros.len()]).silences.is_empty());
        let (room_only, _) = render_signal(&[Part::Gap(6.0)], Some(-50.0));
        assert!(detect(&room_only, &[room_only.len()]).silences.is_empty());
    }

    #[test]
    fn silence_cuts_for_document_pads_subtracts_existing_and_never_empties_clip() {
        let mut doc = create_empty_document("sil", "Silence Test", "2026-12-28T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "rec.mp4".into(),
            original_path: "/tmp/rec.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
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
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: String::new(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        let mut map = HashMap::new();
        map.insert(
            "a1".into(),
            DetectedSilences {
                duration_sec: 10.0,
                silences: vec![
                    // Leading silence: air only on the right (0.0 .. 1.35)
                    SilentStretch {
                        start_sec: 0.0,
                        end_sec: 1.5,
                    },
                    // Mid silence: air on both sides (3.15 .. 5.85)
                    SilentStretch {
                        start_sec: 3.0,
                        end_sec: 6.0,
                    },
                    // Trailing silence: air only on the left (8.65 .. 10.0)
                    SilentStretch {
                        start_sec: 8.5,
                        end_sec: 10.0,
                    },
                ],
            },
        );

        let cuts = silence_cuts_for_document(&doc, &map);
        assert_eq!(cuts.len(), 3);
        assert!((cuts[0].start_sec - 0.0).abs() < 1e-6);
        assert!((cuts[0].end_sec - 1.35).abs() < 1e-6);
        assert!((cuts[1].start_sec - 3.15).abs() < 1e-6);
        assert!((cuts[1].end_sec - 5.85).abs() < 1e-6);
        assert!((cuts[2].start_sec - 8.65).abs() < 1e-6);
        assert!((cuts[2].end_sec - 10.0).abs() < 1e-6);

        // Applying those cuts and running again is idempotent (0 new cuts).
        doc.timeline
            .trim_ranges
            .extend(silence_cuts_to_trim_ranges(&cuts));
        assert!(silence_cuts_for_document(&doc, &map).is_empty());
    }
}
