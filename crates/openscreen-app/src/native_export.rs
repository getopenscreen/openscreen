//! Offline rendering shared by the native editor shells.
use anyhow::{bail, Result};
use crate::scene_assets::{ensure_onnx_runtime_env, resolve_scene_assets_for_document};
use openscreen_compositor::compositor::Compositor;
use openscreen_compositor::config::Cfg;
use openscreen_compositor::cursor::CursorTrack;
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
    use std::sync::atomic::Ordering;
    let started = std::time::Instant::now();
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
    let cursor_smoothing = scene.cursor.smoothing;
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
    comp.set_scene(Some(scene));

    // Preload smoothed fallback cursor track for clip 0 (`EXP-8`); multi-clip timeline_walk loads per-clip tracks with smoothing too.
    let cursor_path = format!("{}.cursor.json", clips[0].screen);
    if Path::new(&cursor_path).is_file() {
        if let Ok(track) = CursorTrack::load(&cursor_path, 0.0, 24.0 * 3600.0) {
            comp.set_cursor(track.smoothed(cursor_smoothing));
        }
    }

    // Write to an atomic `.partial` sibling so Cancel/Error NEVER corrupts an existing destination file (`EXP-5`).
    let ext = if req.format.eq_ignore_ascii_case("gif") {
        "gif"
    } else {
        "mp4"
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

    let ctrl_for_cb = export_ctrl.clone();
    let mut progress_with_cancel = |frames: u64| {
        if cancel_flag.load(Ordering::Relaxed) {
            let _ = ctrl_for_cb.cancel();
        }
        progress(frames);
    };

    let run_res: Result<(u64, f64, f64)> = if req.format.eq_ignore_ascii_case("gif") {
        let params = GifExportParams {
            width: Some(norm_w),
            height: Some(norm_h),
            fps: Some(req.fps.clamp(5, 30)),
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
        .map(|s| (s.frames, s.video_duration_s, req.fps.clamp(5, 30) as f64))
    } else {
        let bitrate = openscreen_core::export::target_mp4_bitrate_bps(
            norm_w,
            norm_h,
            req.fps.clamp(1, 120) as f64,
            req.quality_tier,
        );
        let params = ExportParams {
            width: norm_w,
            height: norm_h,
            fps: Some(req.fps.clamp(1, 120)),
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
    };

    match run_res {
        Ok((frames, video_duration_s, out_fps)) => {
            if cancel_flag.load(Ordering::Relaxed) || export_ctrl.check().is_err() {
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
                let _ = std::fs::remove_file(&partial_path);
                return Err(error.into());
            }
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
