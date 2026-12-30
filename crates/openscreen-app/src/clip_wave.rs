//! Decoded peaks behind `openscreen_core::clip_wave`, shared by the three shells.
use openscreen_core::clip_wave::{
    added_waves, added_waves_for_viewport, clip_waves as project,
    clip_waves_for_viewport as project_viewport, ClipWave, Sounds, WaveViewport,
};
#[cfg(feature = "compositor-bridge")]
use openscreen_core::clip_wave::MAX_PEAK_BLOCKS;
use openscreen_core::document::{AxcutAsset, AxcutDocument};
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

type Peaks = Option<Arc<[f32]>>;
/// File, size and date, the file whose level it is heard at, quantized LUFS target (`None` = Off), and `mix_to_mono`.
type Key = (String, u64, Option<SystemTime>, String, Option<i32>, bool);

/// Keeps the waves of an edited document up to date without blocking its window.
#[derive(Debug)]
pub struct ClipWaves {
    shown: Arc<[ClipWave]>,
    of: Option<AxcutDocument>,
    of_viewport: Option<WaveViewport>,
    checked: Option<Instant>,
    running: Option<mpsc::Receiver<Vec<ClipWave>>>,
    include_added: bool,
}

impl Default for ClipWaves {
    fn default() -> Self {
        Self {
            shown: Vec::new().into(),
            of: None,
            of_viewport: None,
            checked: None,
            running: None,
            include_added: false,
        }
    }
}

fn viewport_materially_changed(prev: Option<WaveViewport>, next: WaveViewport) -> bool {
    let Some(p) = prev else {
        return true;
    };
    let pps_ratio = if p.px_per_sec > 0.0 {
        (next.px_per_sec / p.px_per_sec).max(p.px_per_sec / next.px_per_sec.max(1e-6))
    } else {
        f64::INFINITY
    };
    if pps_ratio >= 1.08 {
        return true;
    }
    let span = (next.visible_end_sec - next.visible_start_sec).max(0.25);
    let shift = (next.visible_start_sec - p.visible_start_sec)
        .abs()
        .max((next.visible_end_sec - p.visible_end_sec).abs());
    shift >= span * 0.15
}

impl ClipWaves {
    /// The added sounds too, under the ids of their tracks.
    pub fn with_added_sounds() -> Self {
        Self { include_added: true, ..Self::default() }
    }

    pub fn shown(&self) -> Arc<[ClipWave]> {
        self.shown.clone()
    }

    pub fn get(&self, clip_id: &str) -> Option<&ClipWave> {
        self.shown.iter().find(|w| w.clip_id == clip_id)
    }

    /// Call from the UI tick (overview resolution). True when the timeline must be redrawn.
    pub fn poll(&mut self, doc: &AxcutDocument) -> bool {
        if let Some(rx) = &self.running {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return false,
                done => {
                    self.running = None;
                    let next = done.unwrap_or_default();
                    let changed = *next != *self.shown;
                    self.shown = next.into();
                    return changed;
                }
            }
        }
        // Comparing a long transcript is not free, a tenth of a second is plenty.
        if self.checked.is_some_and(|at| at.elapsed() < Duration::from_millis(100)) {
            return false;
        }
        self.checked = Some(Instant::now());
        if self.of.as_ref() != Some(doc) || self.of_viewport.is_some() {
            self.of = Some(doc.clone());
            self.of_viewport = None;
            let (tx, rx) = mpsc::channel();
            let (doc, include_added) = (doc.clone(), self.include_added);
            std::thread::spawn(move || {
                let waves = if include_added {
                    all_waves(&doc)
                } else {
                    clip_waves(&doc)
                };
                let _ = tx.send(waves);
            });
            self.running = Some(rx);
        }
        false
    }

    /// Zoom-aware poll (`#1715`): dynamically refines waveform resolution as the user zooms
    /// into the timeline, re-projecting from cached 200-peaks/sec buffers without re-decoding.
    pub fn poll_viewport(&mut self, doc: &AxcutDocument, viewport: WaveViewport) -> bool {
        if let Some(rx) = &self.running {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return false,
                done => {
                    self.running = None;
                    let next = done.unwrap_or_default();
                    let changed = *next != *self.shown;
                    self.shown = next.into();
                    return changed;
                }
            }
        }
        let vp_changed = viewport_materially_changed(self.of_viewport, viewport);
        if !vp_changed && self.checked.is_some_and(|at| at.elapsed() < Duration::from_millis(100)) {
            return false;
        }
        self.checked = Some(Instant::now());
        if vp_changed || self.of.as_ref() != Some(doc) {
            self.of = Some(doc.clone());
            self.of_viewport = Some(viewport);
            let (tx, rx) = mpsc::channel();
            let (doc, include_added) = (doc.clone(), self.include_added);
            std::thread::spawn(move || {
                let waves = if include_added {
                    all_waves_for_viewport(&doc, viewport)
                } else {
                    clip_waves_for_viewport(&doc, viewport)
                };
                let _ = tx.send(waves);
            });
            self.running = Some(rx);
        }
        false
    }
}

/// Decodes missing files, so call it away from the UI thread.
pub fn clip_waves(doc: &AxcutDocument) -> Vec<ClipWave> {
    let target = doc.loudness_target_lufs();
    let mix_to_mono = doc.mix_to_mono();
    project(doc, |asset| sounds(asset, target, mix_to_mono))
}

/// [`clip_waves`], then those of the added sounds.
pub fn all_waves(doc: &AxcutDocument) -> Vec<ClipWave> {
    let target = doc.loudness_target_lufs();
    let mix_to_mono = doc.mix_to_mono();
    let mut waves = clip_waves(doc);
    waves.extend(added_waves(doc, |asset| sounds(asset, target, mix_to_mono)));
    waves
}

/// Zoom-aware clip waveforms tailored to `viewport` (`#1715`).
pub fn clip_waves_for_viewport(doc: &AxcutDocument, viewport: WaveViewport) -> Vec<ClipWave> {
    let target = doc.loudness_target_lufs();
    let mix_to_mono = doc.mix_to_mono();
    project_viewport(doc, viewport, |asset| sounds(asset, target, mix_to_mono))
}

/// Zoom-aware clip + added-sound waveforms tailored to `viewport` (`#1715`).
pub fn all_waves_for_viewport(doc: &AxcutDocument, viewport: WaveViewport) -> Vec<ClipWave> {
    let target = doc.loudness_target_lufs();
    let mix_to_mono = doc.mix_to_mono();
    let mut waves = clip_waves_for_viewport(doc, viewport);
    waves.extend(added_waves_for_viewport(doc, viewport, |asset| {
        sounds(asset, target, mix_to_mono)
    }));
    waves
}

fn sounds(asset: &AxcutAsset, target_lufs: Option<f64>, mix_to_mono: bool) -> Sounds {
    let path = crate::settings_store::resolve_bundled_asset_path(asset.effective_audio_source_path());
    let of = |file: &std::path::Path| {
        peaks(
            &file.to_string_lossy(),
            asset.duration_sec,
            &path,
            target_lufs,
            mix_to_mono,
        )
    };
    match crate::take_sounds::apart(path.as_ref()) {
        Some([voice, system]) => Sounds {
            voice: voice.as_deref().and_then(of),
            system: system.as_deref().and_then(of),
        },
        None => Sounds { voice: of(path.as_ref()), system: None },
    }
}

/// `heard_as` is the file playback levels: both sounds of a take follow its mix.
fn peaks(
    path: &str,
    duration: Option<f64>,
    heard_as: &str,
    target_lufs: Option<f64>,
    mix_to_mono: bool,
) -> Peaks {
    // ponytail: one lock around decoding, per-file locks if imports ever queue up.
    static CACHE: Mutex<Option<HashMap<Key, Peaks>>> = Mutex::new(None);
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let target_key = target_lufs.map(|t| (t * 10.0).round() as i32);
    let key = (
        path.to_owned(),
        meta.len(),
        meta.modified().ok(),
        heard_as.to_owned(),
        target_key,
        mix_to_mono,
    );
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = cache.get_or_insert_default();
    if let Some(hit) = cache.get(&key) {
        return hit.clone();
    }
    // A generated voice can be ten times quieter than the recording next to it.
    // Playback and export level both with this gain, so the curve does too.
    let found = decode(
        path,
        duration.filter(|d| d.is_finite() && *d > 0.),
        mix_to_mono,
    )
    .map(|p| {
        let gain = heard_gain_for_target_with_mono(heard_as, target_lufs, mix_to_mono);
        p.iter().map(|v| (v * gain).min(1.)).collect()
    });
    cache.insert(key, found.clone());
    found
}

/// One minute at a time: an hour of samples would not fit comfortably in memory.
#[cfg(feature = "compositor-bridge")]
fn decode(path: &str, duration: Option<f64>, mix_to_mono: bool) -> Peaks {
    use openscreen_compositor::audio::{decode_clip_audio, AUDIO_OUTPUT_SAMPLE_RATE};
    const WINDOW: f64 = 60.;
    let block = ((AUDIO_OUTPUT_SAMPLE_RATE as f64 / openscreen_core::clip_wave::PEAKS_PER_SEC)
        .round() as usize)
        .max(1);
    let end = duration.unwrap_or(WINDOW);
    let mut out = Vec::new();
    let mut start = 0.;
    while start < end && out.len() < MAX_PEAK_BLOCKS {
        let Ok(Some(mut pcm)) = decode_clip_audio(path, start, (start + WINDOW).min(end)) else {
            break;
        };
        if mix_to_mono {
            openscreen_core::audio_dsp::mix_planar_stereo_to_mono(&mut pcm);
        }
        let frames = pcm.iter().map(Vec::len).max().unwrap_or(0);
        let target_len = ((start * openscreen_core::clip_wave::PEAKS_PER_SEC) as usize).min(MAX_PEAK_BLOCKS);
        if out.len() < target_len {
            out.resize(target_len, 0.);
        }
        let room = MAX_PEAK_BLOCKS.saturating_sub(out.len());
        out.extend(
            (0..frames)
                .step_by(block)
                .take(room)
                .map(|i| {
                    pcm.iter()
                        .flat_map(|c| c.iter().take(i + block).skip(i))
                        .fold(0_f32, |a, b| a.max(b.abs()))
                }),
        );
        start += WINDOW;
    }
    (!out.is_empty()).then(|| out.into())
}

#[cfg(feature = "compositor-bridge")]
pub(crate) fn heard_gain_for_target_with_mono(
    path: &str,
    target_lufs: Option<f64>,
    mix_to_mono: bool,
) -> f32 {
    let Some(target) = target_lufs else {
        return 1.0;
    };
    10_f32.powf(
        openscreen_compositor::audio::loudness_gain_db_for_target_with_mono(
            path,
            target,
            mix_to_mono,
        ) / 20.,
    )
}

#[cfg(not(feature = "compositor-bridge"))]
pub(crate) fn heard_gain_for_target_with_mono(_: &str, _: Option<f64>, _: bool) -> f32 {
    1.
}

#[allow(dead_code)]
pub(crate) fn heard_gain_for_target(path: &str, target_lufs: Option<f64>) -> f32 {
    heard_gain_for_target_with_mono(path, target_lufs, false)
}

#[allow(dead_code)]
pub(crate) fn heard_gain(path: &str) -> f32 {
    heard_gain_for_target(path, Some(-16.0))
}

#[cfg(not(feature = "compositor-bridge"))]
fn decode(_: &str, _: Option<f64>, _: bool) -> Peaks {
    None
}

#[cfg(all(test, feature = "compositor-bridge"))]
mod tests {
    use super::*;

    #[test]
    fn a_quiet_voice_stays_readable_next_to_a_loud_recording() {
        let dir = std::env::temp_dir().join(format!("openscreen-clip-wave-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tone = |name: &str, level: f32| {
            let pcm: Vec<u8> = (0..96_000)
                .map(|i| (i as f32 * 440. * std::f32::consts::TAU / 48_000.).sin() * level * 32_767.)
                .flat_map(|v| (v as i16).to_le_bytes())
                .collect();
            let path = dir.join(name);
            crate::avatar_store::write_pcm16_wav(&path, 48_000, 1, &pcm).unwrap();
            path.to_string_lossy().into_owned()
        };
        let clip = |id: &str, at: f64| {
            serde_json::json!({"id":id,"assetId":id,"sourceStartSec":0.0,"sourceEndSec":2.0,
                "timelineStartSec":at,"timelineEndSec":at + 2.0,"wordRefs":[],"origin":"user","reason":""})
        };
        let doc: AxcutDocument = serde_json::from_value(serde_json::json!({
            "schemaVersion": 9,
            "project": {"id":"p","title":"t","createdAt":"","updatedAt":""},
            "assets": [
                {"id":"loud","kind":"audio","label":"","originalPath":tone("loud.wav", 0.8),"durationSec":2.0},
                {"id":"voice","kind":"audio","label":"","originalPath":tone("voice.wav", 0.07),"durationSec":2.0}
            ],
            "transcripts": [],
            "timeline": {"clips":[clip("loud", 0.0), clip("voice", 2.0)]}
        }))
        .unwrap();
        let waves = clip_waves(&doc);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(waves.len(), 2);
        assert!(waves[1].levels[8] > 0.5, "{:?}", waves[1].levels);
    }
}
