//! Offline rendering shared by the native editor shells.
use anyhow::{bail, Result};
use crate::scene_assets::{ensure_onnx_runtime_env, resolve_scene_assets_for_document};
use openscreen_compositor::compositor::Compositor;
use openscreen_compositor::config::Cfg;
#[cfg(windows)]
use openscreen_compositor::d3d::Backend;
use openscreen_compositor::d3d::Gpu;
use openscreen_compositor::export_control::ExportControl;
use openscreen_compositor::frame_geometry::{live_params_from_scene, webcam_is_real};
use openscreen_compositor::gif_export::{export_gif_cancellable, GifExportParams};
use openscreen_compositor::pipeline::{
    run_composited_multi_cancellable, ClipSource, ExportCodec, ExportParams,
};
use openscreen_compositor::scene::Scene;
use openscreen_core::document::AxcutDocument;
use openscreen_core::scene::{build_scene_description, SceneOutput};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Default minimum interval between non-terminal UI progress notifications (10 Hz, `EXP-P0-1`).
pub const DEFAULT_PROGRESS_THROTTLE_INTERVAL: Duration = Duration::from_millis(100);

static ACTIVE_EXPORTS: AtomicUsize = AtomicUsize::new(0);

/// Returns `true` while any native export (`export_project_native_cancellable`) is actively
/// running. Native shells can query this to suspend live preview GPU loops (`EXP-P0-1`).
pub fn is_native_export_active() -> bool {
    ACTIVE_EXPORTS.load(Ordering::Acquire) > 0
}

/// Process-wide RAII guard tracking active native exports across normal returns, errors, and panics.
struct ExportActiveGuard;

impl ExportActiveGuard {
    fn enter() -> Self {
        ACTIVE_EXPORTS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for ExportActiveGuard {
    fn drop(&mut self) {
        ACTIVE_EXPORTS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Caps high-rate per-frame progress callbacks (60–240+ fps exports) to ~10 Hz while preserving
/// start (`0`), completion (`expected_total` / final frame count), and terminal cancel/error flushes.
pub(crate) struct ExportProgressThrottle {
    min_interval: Duration,
    expected_total: Option<u64>,
    last_seen: Option<u64>,
    last_emitted: Option<u64>,
    last_emitted_at: Option<Instant>,
}

impl ExportProgressThrottle {
    pub(crate) fn new(min_interval: Duration, expected_total: Option<u64>) -> Self {
        Self {
            min_interval,
            expected_total: expected_total.filter(|&t| t > 0),
            last_seen: None,
            last_emitted: None,
            last_emitted_at: None,
        }
    }

    /// Always emit `0` (0%) at export start before rendering begins.
    pub(crate) fn emit_start(&mut self, now: Instant, progress: &mut impl FnMut(u64)) {
        self.last_seen = Some(0);
        self.last_emitted = Some(0);
        self.last_emitted_at = Some(now);
        progress(0);
    }

    /// Record a rendered frame count and forward it on start (`0`), completion
    /// (`>= expected_total`), or once `min_interval` has elapsed since the previous emit.
    pub(crate) fn on_frame(&mut self, frames: u64, now: Instant, progress: &mut impl FnMut(u64)) {
        self.last_seen = Some(frames);
        let is_start = frames == 0 && self.last_emitted != Some(0);
        let is_complete = self.expected_total.is_some_and(|total| frames >= total)
            && self.last_emitted != Some(frames);
        let interval_elapsed = self
            .last_emitted_at
            .is_none_or(|prev| now.saturating_duration_since(prev) >= self.min_interval);
        if is_start || is_complete || (interval_elapsed && self.last_emitted != Some(frames)) {
            self.last_emitted = Some(frames);
            self.last_emitted_at = Some(now);
            progress(frames);
        }
    }

    /// Flush a terminal state: pass `Some(final_frames)` on normal completion so 100% is
    /// always emitted even for short exports, or `None` on cancel/error to flush the last
    /// actually rendered frame without fabricating completion.
    pub(crate) fn flush_terminal(
        &mut self,
        final_frames: Option<u64>,
        progress: &mut impl FnMut(u64),
    ) {
        if let Some(target) = final_frames.or(self.last_seen) {
            if self.last_emitted != Some(target) {
                self.last_emitted = Some(target);
                progress(target);
            }
        }
    }
}

/// Export the current `AxcutDocument` natively to MP4/MOV or GIF via `openscreen-compositor`
/// using the platform compositor, shared audio mix and timeline scene.
pub fn export_project_video(
    doc: &AxcutDocument,
    format: &str,
    width: u32,
    height: u32,
    fps: u32,
    out_path: &Path,
    progress: impl FnMut(u64),
) -> Result<String> {
    export_project_video_cancellable(
        doc,
        format,
        width,
        height,
        fps,
        out_path,
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        progress,
    )
}

/// Structured outcome returned by `export_project_native_cancellable` (`EXP-3`, `EXP-5`).
#[derive(Debug, Clone)]
pub struct NativeExportOutcome {
    pub frames: u64,
    pub video_duration_s: f64,
    pub wall_s: f64,
    pub fps: f64,
    pub output_path: std::path::PathBuf,
    pub output_bytes: u64,
    pub cancelled: bool,
    pub used_cpu_fallback: bool,
}

/// Full native export options matching v2.5.0 MP4 & GIF contracts (`EXP-6`, `EXP-8`, `EXP-9`).
pub struct NativeExportRequest<'a> {
    pub doc: &'a AxcutDocument,
    pub format: &'a str,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub quality_tier: &'a str,
    pub gif_loop: bool,
    pub mute_recording: bool,
    pub out_path: &'a Path,
}

/// Construct a direct `ExportControl` token so UI `Cancel` aborts mid-audio/palette/mux immediately (`EXP-5`).
pub fn new_export_control() -> ExportControl {
    ExportControl::default()
}

#[allow(clippy::too_many_arguments)]
pub fn export_project_video_cancellable(
    doc: &AxcutDocument,
    format: &str,
    width: u32,
    height: u32,
    fps: u32,
    out_path: &Path,
    cancel_flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    progress: impl FnMut(u64),
) -> Result<String> {
    let ctrl = ExportControl::default();
    let req = NativeExportRequest {
        doc,
        format,
        width,
        height,
        fps,
        quality_tier: "1080p",
        gif_loop: true,
        mute_recording: false,
        out_path,
    };
    let out = export_project_native_cancellable(req, cancel_flag, ctrl, progress)?;
    if out.cancelled {
        bail!("Export cancelled");
    }
    Ok(format!(
        "Exported {} frames ({:.1}s @ {:.1} fps) in {:.1}s -> {}",
        out.frames,
        out.video_duration_s,
        out.fps,
        out.wall_s,
        out.output_path.display()
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn export_project_native_cancellable(
    req: NativeExportRequest<'_>,
    cancel_flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    export_ctrl: ExportControl,
    mut progress: impl FnMut(u64),
) -> Result<NativeExportOutcome> {
    // Drains Objective-C objects autoreleased outside per-frame pools on macOS worker threads (#1693).
    // SAFETY: local guard dropped at the end of this scope, so pools pop in LIFO order.
    let _pool = unsafe { openscreen_compositor::autorelease::FramePool::new() };
    let _active_export = ExportActiveGuard::enter();
    let started = Instant::now();
    let _ = ensure_onnx_runtime_env();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let (gpu, used_cpu_fallback) = (Gpu::create_auto(false)?, false);
    #[cfg(windows)]
    let (gpu, used_cpu_fallback) = match Gpu::create_backend(Backend::Hardware, false) {
        Ok(g) => (g, false),
        Err(_) => (Gpu::create_backend(Backend::Cpu, false)?, true),
    };
    // Keep the canvas chosen by the editor or MCP, including small widescreen
    // and portrait exports. The compositor handles even-pixel alignment.
    let (norm_w, norm_h) = Compositor::normalize_render_size(req.width, req.height);
    let comp = Compositor::new_sized(&gpu, norm_w, norm_h)?;

    // Export can start while typing is still being debounced, or immediately
    // after opening a project. Never silently omit a pending freeze frame.
    for clip in req
        .doc
        .timeline
        .clips
        .iter()
        .filter(|c| c.is_synth_speech())
    {
        if let Some(job) = crate::narration_clips::pending_hold(req.doc, &clip.id) {
            job.render()?;
        }
    }
    let mut scene_desc = build_scene_description(
        req.doc,
        SceneOutput {
            width: norm_w,
            height: norm_h,
            fps: Some(req.fps.max(1) as f64),
        },
    );
    resolve_scene_assets_for_document(req.doc, &mut scene_desc);

    for clip in &scene_desc.clips {
        if !Path::new(&clip.screen_path).is_file() {
            bail!("Missing source media for export: {}", clip.screen_path);
        }
    }
    let clips: Vec<ClipSource> = scene_desc
        .clips
        .iter()
        .map(|c| ClipSource {
            screen: c.screen_path.clone(),
            webcam: c.webcam_path.clone(),
            source_start_sec: c.source_start_sec,
            source_end_sec: c.source_end_sec,
            webcam_offset_sec: c.webcam_offset_sec,
            has_audio: c.has_audio && !req.mute_recording,
        })
        .collect();
    if clips.is_empty() {
        bail!("No readable video files to export in this project");
    }

    let json = serde_json::to_string(&scene_desc)?;
    let scene = Scene::from_json(&json)?;
    let has_webcam = clips
        .iter()
        .any(|c| webcam_is_real(&c.webcam, &c.screen) && Path::new(&c.webcam).is_file());
    let mut lp = live_params_from_scene(&scene);
    lp.has_webcam = has_webcam;
    let mut cfg = Cfg::c8();
    cfg.cursor = scene.cursor.show;
    cfg.bg_blur = scene.effects.blur;
    cfg.mblur_n = if scene.effects.motion_blur > 0.01 {
        8
    } else {
        1
    };
    comp.set_live_params(lp);
    // `timeline_walk::walk_composited_timeline` loads, caches, and smooths per-clip cursor tracks
    // with exact spring breaks whenever `scene.is_some()` — no redundant clip-0 preload needed.
    comp.set_scene(Some(scene));

    // Write to an atomic `.partial` sibling so Cancel/Error NEVER corrupts an existing destination file (`EXP-5`).
    let is_gif = req.format.eq_ignore_ascii_case("gif");
    let ext = if is_gif { "gif" } else { "mp4" };
    let effective_fps = if is_gif {
        req.fps.clamp(5, 30)
    } else {
        req.fps.clamp(1, 120)
    };
    let parent = req.out_path.parent().unwrap_or_else(|| Path::new("."));
    let _ = std::fs::create_dir_all(parent);
    let partial_name = format!(
        ".openscreen-{}-{}.partial.{ext}",
        std::process::id(),
        openscreen_core::store::next_unique_id("exp")
    );
    let partial_path = parent.join(partial_name);
    let partial_str = partial_path.to_string_lossy().into_owned();

    let expected_total = openscreen_core::export::speed_adjusted_output_frame_count(
        req.doc,
        effective_fps as f64,
    );
    let mut throttle = ExportProgressThrottle::new(
        DEFAULT_PROGRESS_THROTTLE_INTERVAL,
        (expected_total > 0).then_some(expected_total),
    );
    throttle.emit_start(Instant::now(), &mut progress);

    let run_res: Result<(u64, f64, f64)> = {
        let ctrl_for_cb = export_ctrl.clone();
        let mut progress_with_cancel = |frames: u64| {
            if cancel_flag.load(Ordering::Relaxed) {
                let _ = ctrl_for_cb.cancel();
            }
            throttle.on_frame(frames, Instant::now(), &mut progress);
        };

        if is_gif {
            let params = GifExportParams {
                width: Some(norm_w),
                height: Some(norm_h),
                fps: Some(effective_fps),
                loop_count: Some(if req.gif_loop { 0 } else { 1 }),
                dither: true,
            };
            export_gif_cancellable(
                &clips,
                &partial_path,
                &gpu,
                &comp,
                &cfg,
                &params,
                &mut progress_with_cancel,
                &export_ctrl,
            )
            .map(|s| (s.frames, s.video_duration_s, effective_fps as f64))
        } else {
            let bitrate = openscreen_core::export::target_mp4_bitrate_bps(
                norm_w,
                norm_h,
                effective_fps as f64,
                req.quality_tier,
            );
            let params = ExportParams {
                width: norm_w,
                height: norm_h,
                fps: Some(effective_fps),
                codec: ExportCodec::H264,
                bit_rate: Some(bitrate as i64),
            };
            run_composited_multi_cancellable(
                &clips,
                &partial_str,
                &gpu,
                &comp,
                &cfg,
                &params,
                &mut progress_with_cancel,
                &export_ctrl,
            )
            .map(|s| (s.frames, s.video_duration_s, s.fps))
        }
    };

    match run_res {
        Ok((frames, video_duration_s, out_fps)) => {
            if cancel_flag.load(Ordering::Relaxed) || export_ctrl.check().is_err() {
                throttle.flush_terminal(None, &mut progress);
                let _ = std::fs::remove_file(&partial_path);
                return Ok(NativeExportOutcome {
                    frames,
                    video_duration_s,
                    wall_s: started.elapsed().as_secs_f64(),
                    fps: out_fps,
                    output_path: req.out_path.to_path_buf(),
                    output_bytes: 0,
                    cancelled: true,
                    used_cpu_fallback,
                });
            }
            // The staged file is a sibling. A rename failure (locked target, permissions)
            // must leave the previous export intact.
            if let Err(error) = std::fs::rename(&partial_path, req.out_path) {
                throttle.flush_terminal(None, &mut progress);
                let _ = std::fs::remove_file(&partial_path);
                return Err(error.into());
            }
            throttle.flush_terminal(Some(frames), &mut progress);
            let output_bytes = std::fs::metadata(req.out_path)
                .map(|m| m.len())
                .unwrap_or(0);
            Ok(NativeExportOutcome {
                frames,
                video_duration_s,
                wall_s: started.elapsed().as_secs_f64(),
                fps: out_fps,
                output_path: req.out_path.to_path_buf(),
                output_bytes,
                cancelled: false,
                used_cpu_fallback,
            })
        }
        Err(err) => {
            throttle.flush_terminal(None, &mut progress);
            let _ = std::fs::remove_file(&partial_path);
            let is_cancelled = cancel_flag.load(Ordering::Relaxed)
                || export_ctrl.check().is_err()
                || err.to_string().to_ascii_lowercase().contains("cancel");
            if is_cancelled {
                Ok(NativeExportOutcome {
                    frames: 0,
                    video_duration_s: 0.0,
                    wall_s: started.elapsed().as_secs_f64(),
                    fps: req.fps as f64,
                    output_path: req.out_path.to_path_buf(),
                    output_bytes: 0,
                    cancelled: true,
                    used_cpu_fallback,
                })
            } else {
                Err(err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_throttle_caps_high_fps_callbacks_and_preserves_0_and_100_percent() {
        let start = Instant::now();
        let mut throttle = ExportProgressThrottle::new(Duration::from_millis(100), Some(120));
        let mut emitted = Vec::new();

        // Start 0% is always emitted.
        throttle.emit_start(start, &mut |frames| emitted.push(frames));
        assert_eq!(emitted, vec![0]);

        // Simulate a 200 fps export (5 ms per frame) for 120 frames (600 ms total).
        for f in 1..=120u64 {
            let now = start + Duration::from_millis(f * 5);
            throttle.on_frame(f, now, &mut |frames| emitted.push(frames));
        }
        throttle.flush_terminal(Some(120), &mut |frames| emitted.push(frames));

        // Must start at 0, end at 120 (100%), and emit roughly ~10 Hz (far fewer than 120!).
        assert_eq!(emitted.first().copied(), Some(0));
        assert_eq!(emitted.last().copied(), Some(120));
        assert!(
            emitted.len() <= 10,
            "expected ~10 Hz throttling (~7 ticks for 600ms), got {} ticks: {emitted:?}",
            emitted.len()
        );
        // Every consecutive emitted value must be strictly increasing (no duplicates).
        for pair in emitted.windows(2) {
            assert!(pair[1] > pair[0], "non-monotonic or duplicate progress: {emitted:?}");
        }
    }

    #[test]
    fn progress_throttle_emits_final_100_on_fast_export_under_interval() {
        let start = Instant::now();
        let mut throttle = ExportProgressThrottle::new(Duration::from_millis(100), Some(10));
        let mut emitted = Vec::new();

        throttle.emit_start(start, &mut |frames| emitted.push(frames));
        // Entire 8-frame export completes in 24 ms (shorter than expected_total & throttle window).
        for f in 1..=8u64 {
            throttle.on_frame(
                f,
                start + Duration::from_millis(f * 3),
                &mut |frames| emitted.push(frames),
            );
        }
        throttle.flush_terminal(Some(8), &mut |frames| emitted.push(frames));
        assert_eq!(emitted, vec![0, 8]);
    }

    #[test]
    fn progress_throttle_flushes_last_rendered_frame_on_error_or_cancel_without_faking_100() {
        let start = Instant::now();
        let mut throttle = ExportProgressThrottle::new(Duration::from_millis(100), Some(100));
        let mut emitted = Vec::new();

        throttle.emit_start(start, &mut |frames| emitted.push(frames));
        for f in 1..=25u64 {
            throttle.on_frame(
                f,
                start + Duration::from_millis(f * 5),
                &mut |frames| emitted.push(frames),
            );
        }
        // Frame 20 emitted at 100ms; frames 21..=25 throttled before abort at 125ms.
        assert_eq!(emitted, vec![0, 20]);
        throttle.flush_terminal(None, &mut |frames| emitted.push(frames));
        assert_eq!(emitted, vec![0, 20, 25]);
    }

    #[test]
    fn export_active_guard_tracks_nested_sessions_and_resets_on_drop() {
        assert!(!is_native_export_active());
        {
            let _g1 = ExportActiveGuard::enter();
            assert!(is_native_export_active());
            {
                let _g2 = ExportActiveGuard::enter();
                assert!(is_native_export_active());
            }
            assert!(is_native_export_active());
        }
        assert!(!is_native_export_active());
    }
}
