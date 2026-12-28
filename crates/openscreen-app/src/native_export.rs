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

/// Resolved native export format, container extension, codec, and GIF dither toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedExportFormat {
    pub is_gif: bool,
    pub ext: &'static str,
    pub codec: ExportCodec,
    pub gif_dither: bool,
}

/// Resolve container (`mp4` / `mov` / `gif`), codec (`H264` / `H265` HEVC), and GIF dither flag
/// from `format`, destination `out_path` extension, and optional `doc.legacy_editor` settings
/// (`exportCodec`, `gifDither`), keeping [`NativeExportRequest`] 100% backwards-compatible.
pub fn resolve_export_format_options(
    format: &str,
    out_path: &Path,
    doc: &AxcutDocument,
) -> ResolvedExportFormat {
    let lower = format.trim().to_ascii_lowercase();
    let legacy = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
    let is_gif = lower == "gif"
        || lower.starts_with("gif-")
        || lower.starts_with("gif:")
        || out_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("gif"));
    if is_gif {
        let gif_dither = if lower.contains("nodither") || lower.contains("no-dither") {
            false
        } else {
            legacy
                .and_then(|m| m.get("gifDither"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        };
        return ResolvedExportFormat {
            is_gif: true,
            ext: "gif",
            codec: ExportCodec::H264,
            gif_dither,
        };
    }
    let is_mov = lower == "mov"
        || lower.starts_with("mov-")
        || lower.starts_with("mov:")
        || out_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("mov"));
    let legacy_hevc = legacy
        .and_then(|m| m.get("exportCodec"))
        .and_then(|v| v.as_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("hevc") || s.eq_ignore_ascii_case("h265"));
    let wants_hevc = lower.contains("hevc") || lower.contains("h265") || legacy_hevc;
    ResolvedExportFormat {
        is_gif: false,
        ext: if is_mov { "mov" } else { "mp4" },
        codec: if wants_hevc {
            ExportCodec::H265
        } else {
            ExportCodec::H264
        },
        gif_dither: true,
    }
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
    // Synchronous cancellable AEC3 barrier: ensures `<stem>-voice-aec.wav` is freshly written on
    // disk before `build_scene_description` resolves clip stems -> 100% Preview == Export parity.
    if openscreen_core::take_sounds::echo_cancellation_enabled(req.doc) {
        let cancel_aec = cancel_flag.clone();
        let ctrl_aec = export_ctrl.clone();
        crate::aec_cache::ensure_aec_ready_for_doc(req.doc, move || {
            cancel_aec.load(Ordering::Relaxed) || ctrl_aec.check().is_err()
        })?;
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
    let resolved_fmt = resolve_export_format_options(req.format, req.out_path, req.doc);
    let is_gif = resolved_fmt.is_gif;
    let ext = resolved_fmt.ext;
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
                dither: resolved_fmt.gif_dither,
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
                codec: resolved_fmt.codec,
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

    #[test]
    fn resolve_export_format_options_wires_hevc_mov_and_gif_dither() {
        let mut doc = openscreen_core::document::create_empty_document(
            "fmt",
            "Format Test",
            "2026-12-19T00:00:00Z",
        );

        let mp4 = resolve_export_format_options("mp4", Path::new("out.mp4"), &doc);
        assert!(!mp4.is_gif && mp4.ext == "mp4" && mp4.codec == ExportCodec::H264);

        let mov = resolve_export_format_options("mov", Path::new("out.mov"), &doc);
        assert!(!mov.is_gif && mov.ext == "mov" && mov.codec == ExportCodec::H264);

        let mov_hevc = resolve_export_format_options("mov-hevc", Path::new("out.mov"), &doc);
        assert!(!mov_hevc.is_gif && mov_hevc.ext == "mov" && mov_hevc.codec == ExportCodec::H265);

        let mp4_h265 = resolve_export_format_options("h265", Path::new("out.mp4"), &doc);
        assert!(!mp4_h265.is_gif && mp4_h265.ext == "mp4" && mp4_h265.codec == ExportCodec::H265);

        let gif_def = resolve_export_format_options("gif", Path::new("out.gif"), &doc);
        assert!(gif_def.is_gif && gif_def.ext == "gif" && gif_def.gif_dither);

        let gif_nodither =
            resolve_export_format_options("gif-nodither", Path::new("out.gif"), &doc);
        assert!(gif_nodither.is_gif && !gif_nodither.gif_dither);

        // legacy_editor overrides (`exportCodec: "hevc"`, `gifDither: false`)
        doc.legacy_editor = Some(serde_json::json!({
            "exportCodec": "hevc",
            "gifDither": false
        }));
        let from_legacy_mp4 = resolve_export_format_options("mp4", Path::new("out.mp4"), &doc);
        assert_eq!(from_legacy_mp4.codec, ExportCodec::H265);
        let from_legacy_mov = resolve_export_format_options("", Path::new("clip.MOV"), &doc);
        assert_eq!(from_legacy_mov.ext, "mov");
        assert_eq!(from_legacy_mov.codec, ExportCodec::H265);
        let from_legacy_gif = resolve_export_format_options("gif", Path::new("out.gif"), &doc);
        assert!(from_legacy_gif.is_gif && !from_legacy_gif.gif_dither);
    }

    #[test]
    fn offmenu_shader_effect_created_by_agent_renders_identically_in_preview_and_export() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen-offmenu-gpu-{}",
            openscreen_core::store::next_unique_id("t")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        // Write a tiny 64x64 24-bit solid mid-gray BMP (BGR = 128, 128, 128) with zero extra deps.
        let bmp_path = dir.join("clip.bmp");
        {
            let (w, h) = (64u32, 64u32);
            let pixel_bytes = w * h * 3;
            let file_size = 54 + pixel_bytes;
            let mut bmp = Vec::with_capacity(file_size as usize);
            bmp.extend_from_slice(b"BM");
            bmp.extend_from_slice(&file_size.to_le_bytes());
            bmp.extend_from_slice(&0u32.to_le_bytes());
            bmp.extend_from_slice(&54u32.to_le_bytes());
            bmp.extend_from_slice(&40u32.to_le_bytes());
            bmp.extend_from_slice(&(w as i32).to_le_bytes());
            bmp.extend_from_slice(&(h as i32).to_le_bytes());
            bmp.extend_from_slice(&1u16.to_le_bytes());
            bmp.extend_from_slice(&24u16.to_le_bytes());
            bmp.extend_from_slice(&0u32.to_le_bytes());
            bmp.extend_from_slice(&pixel_bytes.to_le_bytes());
            bmp.extend_from_slice(&2835i32.to_le_bytes());
            bmp.extend_from_slice(&2835i32.to_le_bytes());
            bmp.extend_from_slice(&0u32.to_le_bytes());
            bmp.extend_from_slice(&0u32.to_le_bytes());
            bmp.resize(file_size as usize, 128u8);
            std::fs::write(&bmp_path, &bmp).unwrap();
        }

        let mut doc = openscreen_core::document::create_empty_document(
            "offmenu_gpu",
            "Off-Menu GPU Parity",
            "2026-12-19T00:00:00Z",
        );
        doc.assets.push(
            serde_json::from_value(serde_json::json!({
                "id": "a1",
                "kind": "video",
                "label": "clip.bmp",
                "originalPath": bmp_path.to_string_lossy().into_owned(),
                "durationSec": 2.0,
                "video": { "width": 64, "height": 64, "fps": 30.0 }
            }))
            .unwrap(),
        );
        doc.timeline.clips.push(
            serde_json::from_value(serde_json::json!({
                "id": "c1",
                "assetId": "a1",
                "sourceStartSec": 0.0,
                "sourceEndSec": 2.0,
                "timelineStartSec": 0.0,
                "timelineEndSec": 2.0,
                "origin": "user"
            }))
            .unwrap(),
        );
        doc.legacy_editor = Some(serde_json::json!({
            "wallpaper": "#101010",
            "padding": 0,
            "shadowIntensity": 0,
            "borderRadius": 0,
            "cursorShow": false
        }));

        let gpu = match Gpu::create_auto(false) {
            Ok(g) => g,
            Err(_) => {
                let _ = std::fs::remove_dir_all(&dir);
                return;
            }
        };

        let render_export_frame0 = |d: &AxcutDocument| -> Vec<u8> {
            let mut scene_desc = build_scene_description(
                d,
                SceneOutput {
                    width: 128,
                    height: 128,
                    fps: Some(30.0),
                },
            );
            resolve_scene_assets_for_document(d, &mut scene_desc);
            let scene = Scene::from_json(&serde_json::to_string(&scene_desc).unwrap()).unwrap();
            let comp = Compositor::new_sized(&gpu, 128, 128).unwrap();
            let mut lp = live_params_from_scene(&scene);
            lp.has_webcam = false;
            comp.set_live_params(lp);
            comp.set_scene(Some(scene));
            let mut cfg = Cfg::c8();
            cfg.mblur_n = 1;
            let clips = vec![ClipSource {
                screen: bmp_path.to_string_lossy().into_owned(),
                webcam: String::new(),
                source_start_sec: 0.0,
                source_end_sec: 2.0,
                webcam_offset_sec: 0.0,
                has_audio: false,
            }];
            let frames = unsafe {
                openscreen_compositor::timeline_walk::render_frames(
                    &clips, &gpu, &comp, &cfg, 30, &[0],
                )
            }
            .unwrap();
            assert_eq!(frames.len(), 1);
            frames[0].rgba.clone()
        };

        let baseline = render_export_frame0(&doc);

        // Agent creates a custom Off-Menu WGSL shader via in-app tool + native GPU compiler check!
        let add_args = serde_json::json!({
            "startSec": 0.0,
            "endSec": 2.0,
            "effect": {
                "name": "Neon Lime Tint",
                "target": "image",
                "code": "fn effect(uv: vec2<f32>) -> vec4<f32> {\n    let c = frame(uv);\n    return mix(c, vec4<f32>(0.0, 1.0, 0.0, 1.0), params.strength);\n}\n",
                "params": [
                    { "name": "strength", "label": "Strength", "type": "number", "default": 1.0, "min": 0.0, "max": 1.0 }
                ]
            }
        });
        let add_res = openscreen_core::shader_effects::apply_shader_effect_op(
            &doc,
            "addEffect",
            &add_args,
            Some(&crate::mcp_runtime::check_shader_effect_native),
        );
        assert!(add_res.ok, "addEffect failed: {}", add_res.result_json);
        let mutated_doc = add_res.document.expect("mutated doc");

        let with_fx_export = render_export_frame0(&mutated_doc);
        assert_eq!(baseline.len(), with_fx_export.len());
        let center_idx = (64 * 128 + 64) * 4;
        assert!(
            baseline[center_idx].abs_diff(baseline[center_idx + 1]) < 10,
            "baseline center should be neutral gray: {:?}",
            &baseline[center_idx..center_idx + 4]
        );
        assert!(
            with_fx_export[center_idx] < 10
                && with_fx_export[center_idx + 1] > 245
                && with_fx_export[center_idx + 2] < 10,
            "Off-Menu shader must visibly tint GPU pixels bright green: {:?}",
            &with_fx_export[center_idx..center_idx + 4]
        );

        // Verify Preview path produces bit-for-bit identical GPU pixels as Export path!
        #[cfg(windows)]
        {
            let mut scene_desc = build_scene_description(
                &mutated_doc,
                SceneOutput {
                    width: 128,
                    height: 128,
                    fps: Some(30.0),
                },
            );
            resolve_scene_assets_for_document(&mutated_doc, &mut scene_desc);
            let scene = Scene::from_json(&serde_json::to_string(&scene_desc).unwrap()).unwrap();
            let comp = Compositor::new_sized(&gpu, 128, 128).unwrap();
            let mut lp = live_params_from_scene(&scene);
            lp.has_webcam = false;
            comp.set_live_params(lp);
            comp.set_scene(Some(scene));
            comp.set_timeline_time(Some(0.0));
            comp.set_programme_time(Some(0.0));
            let mut cfg = Cfg::c8();
            cfg.mblur_n = 1;
            let mut dec = unsafe {
                openscreen_compositor::pipeline::Decoder::open(
                    bmp_path.to_string_lossy().as_ref(),
                    &gpu,
                )
            }
            .unwrap();
            let sf = unsafe { dec.seek_to(0.0) }.unwrap();
            assert!(!sf.is_null());
            unsafe { comp.compose_frame(sf, sf, 0.0, &cfg) }.unwrap();
            let (_, _, with_fx_preview) = unsafe { comp.readback_direct() }.unwrap();
            assert_eq!(
                with_fx_preview, with_fx_export,
                "Off-Menu shader Preview GPU pixels must match Export GPU pixels bit-for-bit"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
