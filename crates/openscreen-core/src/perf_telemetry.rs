//! Opt-in zero-overhead performance telemetry (`OPENSCREEN_PERF_LOG=<path>`).
//!
//! When `OPENSCREEN_PERF_LOG` is unset, every recording method returns immediately after
//! a single relaxed `AtomicBool` check (zero heap allocations, zero syscalls).
//! When set, collects frame/scrub/decode/playback-rate metrics and flushes clean JSON
//! periodically and on flush so cross-platform benchmarks (Windows Direct3D/UIA,
//! macOS Metal/VoiceOver, Linux Vulkan/AT-SPI) can verify Screen-Studio-grade fluidity.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;

const MAX_SAMPLES: usize = 8192;

#[derive(Debug, Default, Clone, Serialize)]
pub struct PercentileStats {
    pub count: usize,
    pub min_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    pub mean_ms: f64,
}

#[derive(Debug, Clone, Serialize)]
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
    /// Cross-platform accessibility tree sync counter (UIA / VoiceOver / AT-SPI).
    pub a11y_syncs_total: u64,
    pub a11y_syncs_during_scrub: u64,
    /// Legacy Windows Round 9.6 JSON aliases kept in sync with `a11y_syncs_*`.
    pub uia_syncs_total: u64,
    pub uia_syncs_during_scrub: u64,
    pub video_cache_hits: u64,
    pub video_keyframe_previews: u64,
    pub video_exact_decodes: u64,
    /// Cross-platform hardware video decode flag (D3D11VA / VideoToolbox / VAAPI).
    pub video_hw_decode: Option<bool>,
    /// Optional platform hardware decode backend label (e.g. `"d3d11va"`, `"videotoolbox"`, `"vaapi"`).
    pub hw_backend: Option<String>,
    /// Legacy Windows Round 9.6 JSON alias for hardware decode status.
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
    a11y_syncs_total: u64,
    a11y_syncs_during_scrub: u64,
    video_cache_hits: u64,
    video_keyframe_previews: u64,
    video_exact_decodes: u64,
    video_hw_decode: Option<bool>,
    hw_backend: Option<String>,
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
            a11y_syncs_total: self.a11y_syncs_total,
            a11y_syncs_during_scrub: self.a11y_syncs_during_scrub,
            uia_syncs_total: self.a11y_syncs_total,
            uia_syncs_during_scrub: self.a11y_syncs_during_scrub,
            video_cache_hits: self.video_cache_hits,
            video_keyframe_previews: self.video_keyframe_previews,
            video_exact_decodes: self.video_exact_decodes,
            video_hw_decode: self.video_hw_decode,
            hw_backend: self.hw_backend.clone(),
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
                a11y_syncs_total: 0,
                a11y_syncs_during_scrub: 0,
                video_cache_hits: 0,
                video_keyframe_previews: 0,
                video_exact_decodes: 0,
                video_hw_decode: None,
                hw_backend: None,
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

    /// Record an accessibility tree sync (UIA on Windows, VoiceOver on macOS, AT-SPI on Linux).
    pub fn record_a11y_sync(&self, during_scrub: bool) {
        if !self.is_enabled() {
            return;
        }
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(ref mut inner) = *guard {
                inner.a11y_syncs_total = inner.a11y_syncs_total.saturating_add(1);
                if during_scrub {
                    inner.a11y_syncs_during_scrub =
                        inner.a11y_syncs_during_scrub.saturating_add(1);
                }
            }
        }
    }

    /// Windows UIA alias for [`Self::record_a11y_sync`].
    pub fn record_uia_sync(&self, during_scrub: bool) {
        self.record_a11y_sync(during_scrub);
    }

    /// Record a video decode event with optional platform hardware backend label.
    pub fn record_video_decode_with_backend(
        &self,
        decode_ms: f64,
        cache_hit: bool,
        keyframe_preview: bool,
        is_hw: Option<bool>,
        backend: Option<&str>,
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
                    inner.video_keyframe_previews =
                        inner.video_keyframe_previews.saturating_add(1);
                } else {
                    inner.video_exact_decodes = inner.video_exact_decodes.saturating_add(1);
                }
                if is_hw.is_some() {
                    inner.video_hw_decode = is_hw;
                    if backend.is_none() || backend == Some("d3d11va") {
                        inner.video_d3d11va_hw = is_hw;
                    }
                }
                if let Some(b) = backend {
                    if !b.is_empty() {
                        inner.hw_backend = Some(b.to_string());
                    }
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
        self.record_video_decode_with_backend(
            decode_ms,
            cache_hit,
            keyframe_preview,
            is_hw,
            None,
        );
    }

    pub fn snapshot_report(&self) -> Option<PerfSummaryReport> {
        if !self.is_enabled() {
            return None;
        }
        let guard = self.inner.lock().ok()?;
        guard.as_ref().map(|inner| inner.build_report())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perf_telemetry_disabled_is_noop_and_enabled_flushes_both_legacy_and_portable_fields() {
        let off = PerfTelemetry::disabled();
        assert!(!off.is_enabled());
        off.record_ui_frame(2.0, true, false, 0.5, Some(1.0));
        off.record_a11y_sync(true);
        assert!(off.snapshot_report().is_none());

        let tmp = std::env::temp_dir().join(format!(
            "openscreen-core-perf-test-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);

        let perf = PerfTelemetry::with_path(tmp.clone());
        assert!(perf.is_enabled());
        perf.record_ui_frame(4.2, false, true, 1.0, Some(3.1));
        perf.record_ui_frame(3.8, true, false, 1.1, None);
        perf.record_a11y_sync(false);
        perf.record_uia_sync(true);
        perf.record_video_decode_with_backend(
            2.5,
            false,
            false,
            Some(true),
            Some("videotoolbox"),
        );
        perf.flush_now();

        let report = perf.snapshot_report().expect("report available");
        assert_eq!(report.frames_presented, 2);
        assert_eq!(report.a11y_syncs_total, 2);
        assert_eq!(report.a11y_syncs_during_scrub, 1);
        assert_eq!(report.uia_syncs_total, 2);
        assert_eq!(report.uia_syncs_during_scrub, 1);
        assert_eq!(report.video_hw_decode, Some(true));
        assert_eq!(report.hw_backend.as_deref(), Some("videotoolbox"));

        let raw = std::fs::read_to_string(&tmp).expect("perf json written");
        let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(parsed["uia_syncs_total"], 2);
        assert_eq!(parsed["a11y_syncs_total"], 2);
        assert_eq!(parsed["hw_backend"], "videotoolbox");
        let _ = std::fs::remove_file(&tmp);
    }
}
