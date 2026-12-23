//! Decoded peaks behind `openscreen_core::clip_wave`, shared by the three shells.
use openscreen_core::clip_wave::{clip_waves as project, ClipWave};
use openscreen_core::document::AxcutDocument;
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

type Peaks = Option<Arc<[f32]>>;
type Key = (String, u64, Option<SystemTime>);

/// Keeps the waves of an edited document up to date without blocking its window.
#[derive(Debug)]
pub struct ClipWaves {
    shown: Arc<[ClipWave]>,
    of: Option<AxcutDocument>,
    checked: Option<Instant>,
    running: Option<mpsc::Receiver<Vec<ClipWave>>>,
}

impl Default for ClipWaves {
    fn default() -> Self {
        Self { shown: Vec::new().into(), of: None, checked: None, running: None }
    }
}

impl ClipWaves {
    pub fn shown(&self) -> Arc<[ClipWave]> {
        self.shown.clone()
    }

    pub fn get(&self, clip_id: &str) -> Option<&[f32]> {
        self.shown.iter().find(|w| w.clip_id == clip_id).map(|w| &w.levels[..])
    }

    /// Call from the UI tick. True when the timeline must be redrawn.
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
        if self.of.as_ref() != Some(doc) {
            self.of = Some(doc.clone());
            let (tx, rx) = mpsc::channel();
            let doc = doc.clone();
            std::thread::spawn(move || tx.send(clip_waves(&doc)));
            self.running = Some(rx);
        }
        false
    }
}

/// Decodes missing files, so call it away from the UI thread.
pub fn clip_waves(doc: &AxcutDocument) -> Vec<ClipWave> {
    project(doc, |asset| {
        let path = crate::settings_store::resolve_bundled_asset_path(asset.effective_audio_source_path());
        peaks(&path, asset.duration_sec)
    })
}

fn peaks(path: &str, duration: Option<f64>) -> Peaks {
    // ponytail: one lock around decoding, per-file locks if imports ever queue up.
    static CACHE: Mutex<Option<HashMap<Key, Peaks>>> = Mutex::new(None);
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let key = (path.to_owned(), meta.len(), meta.modified().ok());
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = cache.get_or_insert_default();
    if let Some(hit) = cache.get(&key) {
        return hit.clone();
    }
    let found = decode(path, duration.filter(|d| d.is_finite() && *d > 0.));
    cache.insert(key, found.clone());
    found
}

/// One minute at a time: an hour of samples would not fit comfortably in memory.
#[cfg(feature = "compositor-bridge")]
fn decode(path: &str, duration: Option<f64>) -> Peaks {
    use openscreen_compositor::audio::{decode_clip_audio, AUDIO_OUTPUT_SAMPLE_RATE};
    const WINDOW: f64 = 60.;
    let block = (AUDIO_OUTPUT_SAMPLE_RATE as f64 / openscreen_core::clip_wave::PEAKS_PER_SEC) as usize;
    let end = duration.unwrap_or(WINDOW);
    let mut out = Vec::new();
    let mut start = 0.;
    while start < end {
        let Ok(Some(pcm)) = decode_clip_audio(path, start, (start + WINDOW).min(end)) else { break };
        let frames = pcm.iter().map(Vec::len).max().unwrap_or(0);
        out.resize((start * openscreen_core::clip_wave::PEAKS_PER_SEC) as usize, 0.);
        out.extend((0..frames).step_by(block).map(|i| {
            pcm.iter()
                .flat_map(|c| c.iter().take(i + block).skip(i))
                .fold(0_f32, |a, b| a.max(b.abs()))
        }));
        start += WINDOW;
    }
    (!out.is_empty()).then(|| out.into())
}

#[cfg(not(feature = "compositor-bridge"))]
fn decode(_: &str, _: Option<f64>) -> Peaks {
    None
}
