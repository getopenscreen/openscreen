//! Opt-in zero-overhead performance telemetry (`OPENSCREEN_PERF_LOG=<path>`).
//!
//! When `OPENSCREEN_PERF_LOG` is unset, every recording method returns immediately after
//! a single relaxed `AtomicBool` check (zero heap allocations, zero syscalls).
//! When set, collects frame/scrub/decode/playback-rate metrics and flushes clean JSON
//! periodically and on drop so live benchmarks can verify Screen-Studio-grade fluidity.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;

const MAX_SAMPLES: usize = 8192;

#[derive(Debug, Default, Serialize)]
pub struct PercentileStats {
    pub count: usize,
    pub min_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    pub mean_ms: f64,
}

#[derive(Debug, Serialize)]
pub struct PerfSummaryReport {
    pub elapsed_wall_sec: f64,
    pub frames_presented: u64,
    pub effective_ui_fps: f64,
    pub active_playback_ui_fps: f64,
    pub scrub_ui_fps: f64,
    pub ui_frame_ms: PercentileStats,
    pub scrub_ui_frame_ms: PercentileStats,
    pub mouse_to_present_ms: PercentileStats,
    pub video_decode_ms: PercentileStats,
    pub playback_rate_measured: Option<f64>,
    pub playback_wall_span_sec: f64,
    pub playback_timeline_span_sec: f64,
    pub uia_syncs_total: u64,
    pub uia_syncs_during_scrub: u64,
    pub video_cache_hits: u64,
    pub video_keyframe_previews: u64,
    pub video_exact_decodes: u64,
    pub video_d3d11va_hw: Option<bool>,
}

struct PerfInner {
    path: PathBuf,
    started: Instant,
    last_flush: Instant,
    frames_presented: u64,
    playback_frames: u64,
    playback_wall_accum: f64,
    scrub_frames: u64,
    scrub_wall_accum: f64,
    last_frame_instant: Option<Instant>,
    ui_frame_ms: Vec<f64>,
    scrub_ui_frame_ms: Vec<f64>,
    mouse_to_present_ms: Vec<f64>,
    video_decode_ms: Vec<f64>,
    /// `(wall_sec, timeline_sec)` recorded during continuous playback segments.
    playback_first: Option<(f64, f64)>,
    playback_last: Option<(f64, f64)>,
    best_playback_span: Option<(f64, f64)>,
    uia_syncs_total: u64,
    uia_syncs_during_scrub: u64,
    video_cache_hits: u64,
    video_keyframe_previews: u64,
    video_exact_decodes: u64,
    video_d3d11va_hw: Option<bool>,
}

impl PerfInner {
    fn push_bounded(buf: &mut Vec<f64>, val: f64) {
        if !val.is_finite() || val < 0.0 {
            return;
        }
        if buf.len() >= MAX_SAMPLES {
            buf.remove(0);
        }
        buf.push(val);
    }

    fn compute_stats(samples: &[f64]) -> PercentileStats {
        if samples.is_empty() {
            return PercentileStats::default();
        }
        let mut sorted: Vec<f64> = samples.to_vec();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let n = sorted.len();
        let sum: f64 = sorted.iter().sum();
        let pct = |p: f64| -> f64 {
            let idx = ((n as f64 - 1.0) * p).round().clamp(0.0, (n - 1) as f64) as usize;
            sorted[idx]
        };
        PercentileStats {
            count: n,
            min_ms: sorted[0],
            p50_ms: pct(0.50),
            p95_ms: pct(0.95),
            max_ms: sorted[n - 1],
            mean_ms: sum / (n as f64),
        }
    }

    fn build_report(&self) -> PerfSummaryReport {
        let elapsed_wall_sec = self.started.elapsed().as_secs_f64().max(1e-6);
        let effective_ui_fps = self.frames_presented as f64 / elapsed_wall_sec;
        let active_playback_ui_fps = if self.playback_wall_accum > 0.05 {
            self.playback_frames as f64 / self.playback_wall_accum
        } else {
            0.0
        };
        let scrub_ui_fps = if self.scrub_wall_accum > 0.05 {
            self.scrub_frames as f64 / self.scrub_wall_accum
        } else {
            0.0
        };
        let active_span = match (self.playback_first, self.playback_last) {
            (Some((w0, t0)), Some((w1, t1))) if w1 - w0 >= 0.25 => Some((w1 - w0, t1 - t0)),
            _ => None,
        };
        let best_span = match (self.best_playback_span, active_span) {
            (Some(a), Some(b)) => Some(if b.0 >= a.0 { b } else { a }),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let (playback_rate_measured, playback_wall_span_sec, playback_timeline_span_sec) =
            match best_span {
                Some((dw, dt)) if dw >= 0.25 => (Some(dt / dw), dw, dt),
                _ => (None, 0.0, 0.0),
            };

        PerfSummaryReport {
            elapsed_wall_sec,
            frames_presented: self.frames_presented,
            effective_ui_fps,
            active_playback_ui_fps,
            scrub_ui_fps,
            ui_frame_ms: Self::compute_stats(&self.ui_frame_ms),
            scrub_ui_frame_ms: Self::compute_stats(&self.scrub_ui_frame_ms),
            mouse_to_present_ms: Self::compute_stats(&self.mouse_to_present_ms),
            video_decode_ms: Self::compute_stats(&self.video_decode_ms),
            playback_rate_measured,
            playback_wall_span_sec,
            playback_timeline_span_sec,
            uia_syncs_total: self.uia_syncs_total,
            uia_syncs_during_scrub: self.uia_syncs_during_scrub,
            video_cache_hits: self.video_cache_hits,
            video_keyframe_previews: self.video_keyframe_previews,
            video_exact_decodes: self.video_exact_decodes,
            video_d3d11va_hw: self.video_d3d11va_hw,
        }
    }

    fn flush(&mut self) {
        self.last_flush = Instant::now();
        let report = self.build_report();
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&report) {
            let tmp = self.path.with_extension("tmp");
            if std::fs::write(&tmp, &bytes).is_ok()
                && std::fs::rename(&tmp, &self.path).is_err()
            {
                let _ = std::fs::write(&self.path, &bytes);
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
}

/// Thread-safe handle for opt-in performance telemetry (`OPENSCREEN_PERF_LOG`).
#[derive(Clone)]
pub struct PerfTelemetry {
    enabled: Arc<AtomicBool>,
    inner: Arc<Mutex<Option<PerfInner>>>,
}

impl Default for PerfTelemetry {
    fn default() -> Self {
        Self::from_env()
    }
}

impl PerfTelemetry {
    pub fn from_env() -> Self {
        match std::env::var_os("OPENSCREEN_PERF_LOG") {
            Some(p) if !p.is_empty() => Self::with_path(PathBuf::from(p)),
            _ => Self::disabled(),
        }
    }

    pub fn disabled() -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(false)),
            inner: Arc::new(Mutex::new(None)),
        }
    }

    pub fn with_path(path: PathBuf) -> Self {
        let now = Instant::now();
        Self {
            enabled: Arc::new(AtomicBool::new(true)),
            inner: Arc::new(Mutex::new(Some(PerfInner {
                path,
                started: now,
                last_flush: now,
                frames_presented: 0,
                playback_frames: 0,
                playback_wall_accum: 0.0,
                scrub_frames: 0,
                scrub_wall_accum: 0.0,
                last_frame_instant: None,
                ui_frame_ms: Vec::with_capacity(512),
                scrub_ui_frame_ms: Vec::with_capacity(512),
                mouse_to_present_ms: Vec::with_capacity(512),
                video_decode_ms: Vec::with_capacity(512),
                playback_first: None,
                playback_last: None,
                best_playback_span: None,
                uia_syncs_total: 0,
                uia_syncs_during_scrub: 0,
                video_cache_hits: 0,
                video_keyframe_previews: 0,
                video_exact_decodes: 0,
                video_d3d11va_hw: None,
            }))),
        }
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn record_ui_frame(
        &self,
        frame_ms: f64,
        playing: bool,
        scrubbing: bool,
        timeline_sec: f64,
        mouse_to_present_ms: Option<f64>,
    ) {
        if !self.is_enabled() {
            return;
        }
        let Ok(mut guard) = self.inner.lock() else {
            return;
        };
        let Some(ref mut inner) = *guard else {
            return;
        };
        let now = Instant::now();
        let frame_dt = inner
            .last_frame_instant
            .map(|prev| now.saturating_duration_since(prev).as_secs_f64().clamp(0.0, 0.25))
            .unwrap_or(0.0);
        inner.last_frame_instant = Some(now);
        inner.frames_presented = inner.frames_presented.saturating_add(1);
        PerfInner::push_bounded(&mut inner.ui_frame_ms, frame_ms);
        if scrubbing {
            inner.scrub_frames = inner.scrub_frames.saturating_add(1);
            inner.scrub_wall_accum += frame_dt;
            PerfInner::push_bounded(&mut inner.scrub_ui_frame_ms, frame_ms);
        }
        if let Some(m2p) = mouse_to_present_ms {
            PerfInner::push_bounded(&mut inner.mouse_to_present_ms, m2p);
        }
        if playing && !scrubbing {
            inner.playback_frames = inner.playback_frames.saturating_add(1);
            inner.playback_wall_accum += frame_dt;
            let wall_s = inner.started.elapsed().as_secs_f64();
            match (inner.playback_first, inner.playback_last) {
                (None, _) => {
                    inner.playback_first = Some((wall_s, timeline_sec));
                    inner.playback_last = Some((wall_s, timeline_sec));
                }
                (Some((w0, t0)), Some((_, prev_t))) => {
                    // Reset segment on explicit backward seek or jump
                    if timeline_sec + 0.05 < prev_t {
                        if wall_s - w0 >= 0.25 {
                            let span = (wall_s - w0, prev_t - t0);
                            if inner.best_playback_span.is_none_or(|b| span.0 > b.0) {
                                inner.best_playback_span = Some(span);
                            }
                        }
                        inner.playback_first = Some((wall_s, timeline_sec));
                        inner.playback_last = Some((wall_s, timeline_sec));
                    } else {
                        inner.playback_last = Some((wall_s, timeline_sec));
                    }
                }
                _ => {}
            }
        } else if let (Some((w0, t0)), Some((w1, t1))) =
            (inner.playback_first.take(), inner.playback_last.take())
        {
            if w1 - w0 >= 0.25 {
                let span = (w1 - w0, t1 - t0);
                if inner.best_playback_span.is_none_or(|b| span.0 > b.0) {
                    inner.best_playback_span = Some(span);
                }
            }
        }
        if inner.last_flush.elapsed().as_secs_f64() >= 1.5 {
            inner.flush();
        }
    }

    pub fn record_uia_sync(&self, during_scrub: bool) {
        if !self.is_enabled() {
            return;
        }
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(ref mut inner) = *guard {
                inner.uia_syncs_total = inner.uia_syncs_total.saturating_add(1);
                if during_scrub {
                    inner.uia_syncs_during_scrub = inner.uia_syncs_during_scrub.saturating_add(1);
                }
            }
        }
    }

    pub fn record_video_decode(
        &self,
        decode_ms: f64,
        cache_hit: bool,
        keyframe_preview: bool,
        is_hw: Option<bool>,
    ) {
        if !self.is_enabled() {
            return;
        }
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(ref mut inner) = *guard {
                PerfInner::push_bounded(&mut inner.video_decode_ms, decode_ms);
                if cache_hit {
                    inner.video_cache_hits = inner.video_cache_hits.saturating_add(1);
                } else if keyframe_preview {
                    inner.video_keyframe_previews = inner.video_keyframe_previews.saturating_add(1);
                } else {
                    inner.video_exact_decodes = inner.video_exact_decodes.saturating_add(1);
                }
                if is_hw.is_some() {
                    inner.video_d3d11va_hw = is_hw;
                }
            }
        }
    }

    pub fn flush_now(&self) {
        if !self.is_enabled() {
            return;
        }
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(ref mut inner) = *guard {
                inner.flush();
            }
        }
    }
}
