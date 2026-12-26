//! Real frame rendering and extraction backend for `getFrames`, `getContactSheet`,
//! and `getBeforeAfter`.
//!
//! - **Composed project frames (`render_project_frames`):**
//!   Under `#[cfg(feature = "compositor-bridge")]`, renders directly through
//!   `openscreen_compositor::timeline_walk::render_frames` on the exact export frame
//!   grid (honoring trims, speed regions, backgrounds, zooms, cursor, annotations, and
//!   shader effects). Without `compositor-bridge`, falls back to extracting real frames
//!   from each clip's underlying video file via FFmpeg (`find_ffmpeg_binary()`).
//! - **Raw video file frames (`extract_video_file_frames`):**
//!   Extracts real frames via FFmpeg (`-f image2pipe -vcodec mjpeg -`).
//!
//! Never fabricates placeholder or synthetic frames: if neither the compositor nor FFmpeg
//! can produce real pixels, a clear structured error is returned.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use openscreen_core::audio_live::doc_speed_spans;
use openscreen_core::document::AxcutDocument;
use openscreen_core::scene::{build_scene_description, compute_export_dimensions, SceneOutput};
use openscreen_core::timeline::project_raw_timeline_sec_to_playback;

use crate::scene_assets::resolve_scene_assets_for_document;
use crate::settings_store;

/// Default width matching `electron/mcp/media-tools.ts#FRAME_WIDTH`.
pub const DEFAULT_FRAME_WIDTH: u32 = 1280;
/// Full native width sentinel (`electron/mcp/media-tools.ts#FULL_WIDTH`).
pub const FULL_FRAME_WIDTH: u32 = 16_384;
/// Default export frame grid (`electron/mcp/media-tools.ts#EXPORT_FPS`).
pub const EXPORT_FPS: u32 = 60;

/// One extracted or rendered JPEG frame at a requested timestamp.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedFrame {
    pub sec: f64,
    pub width: u32,
    pub height: u32,
    pub jpeg: Vec<u8>,
}

/// Last ruler timestamp covered by any clip on the document's timeline.
pub fn ruler_end_sec(doc: &AxcutDocument) -> f64 {
    doc.timeline
        .clips
        .iter()
        .map(|c| c.timeline_end_sec)
        .fold(0.0_f64, f64::max)
}

/// Project a RAW ruler second onto the trim- and speed-adjusted export programme clock.
pub fn programme_sec_of(doc: &AxcutDocument, ruler_sec: f64) -> f64 {
    let speeds = doc_speed_spans(doc);
    project_raw_timeline_sec_to_playback(
        &doc.timeline.clips,
        &doc.timeline.trim_ranges,
        ruler_sec,
        &speeds,
    )
}

/// Map ruler timestamps (seconds) to output frame indices on an `fps` export grid,
/// matching `electron/mcp/media-tools.ts#renderProjectShots`.
pub fn ruler_times_to_frame_indices(doc: &AxcutDocument, ruler_times: &[f64], fps: u32) -> Vec<u64> {
    let fps_f = fps.max(1) as f64;
    let end_ruler = ruler_end_sec(doc);
    let end_prog = programme_sec_of(doc, end_ruler);
    let last_index = ((end_prog * fps_f - 1e-6).ceil() as i64 - 1).max(0) as u64;

    ruler_times
        .iter()
        .map(|&sec| {
            let clamped = if sec.is_finite() {
                sec.max(0.0).min(end_ruler)
            } else {
                0.0
            };
            let prog = programme_sec_of(doc, clamped);
            ((prog * fps_f + 1e-6).floor().max(0.0) as u64).min(last_index)
        })
        .collect()
}

/// Render composed project frames at the requested `ruler_times` on the default 60 fps
/// export grid, scaled down to at most `max_width` pixels wide (0 keeps native size).
pub fn render_project_frames(
    doc: &AxcutDocument,
    ruler_times: &[f64],
    max_width: u32,
) -> Result<Vec<ExtractedFrame>> {
    render_project_frames_at_fps(doc, ruler_times, EXPORT_FPS, max_width)
}

/// Render composed project frames at the requested `ruler_times` on an explicit `fps` grid.
pub fn render_project_frames_at_fps(
    doc: &AxcutDocument,
    ruler_times: &[f64],
    fps: u32,
    max_width: u32,
) -> Result<Vec<ExtractedFrame>> {
    if ruler_times.is_empty() {
        return Ok(Vec::new());
    }
    if doc.timeline.clips.is_empty() {
        bail!("This project's timeline has no clip to show.");
    }
    for clip in &doc.timeline.clips {
        let has_media = doc
            .assets
            .iter()
            .find(|a| a.id == clip.asset_id)
            .is_some_and(|a| !a.original_path.is_empty());
        if !has_media {
            bail!("A clip on this timeline has no media file: its frames cannot be placed.");
        }
    }

    for clip in doc.timeline.clips.iter().filter(|c| c.is_synth_speech()) {
        if let Some(job) = crate::narration_clips::pending_hold(doc, &clip.id) {
            job.render()?;
        }
    }

    let eff_fps = fps.max(1);
    let (out_w, out_h) = compute_export_dimensions(doc, "good", None);
    let mut scene_desc = build_scene_description(
        doc,
        SceneOutput {
            width: out_w,
            height: out_h,
            fps: Some(eff_fps as f64),
        },
    );
    resolve_scene_assets_for_document(doc, &mut scene_desc);

    if scene_desc.clips.is_empty() {
        bail!("This project's timeline has no clip to show.");
    }
    for clip in &scene_desc.clips {
        if !Path::new(&clip.screen_path).is_file() {
            bail!("Missing source media for frame rendering: {}", clip.screen_path);
        }
    }

    #[cfg(feature = "compositor-bridge")]
    {
        render_with_compositor(doc, &scene_desc, ruler_times, eff_fps, out_w, out_h, max_width)
    }

    #[cfg(not(feature = "compositor-bridge"))]
    {
        render_with_ffmpeg_fallback(doc, ruler_times, max_width)
    }
}

#[cfg(feature = "compositor-bridge")]
fn render_with_compositor(
    doc: &AxcutDocument,
    scene_desc: &openscreen_core::scene::SceneDescription,
    ruler_times: &[f64],
    fps: u32,
    out_w: u32,
    out_h: u32,
    max_width: u32,
) -> Result<Vec<ExtractedFrame>> {
    use std::collections::HashMap;

    use openscreen_compositor::compositor::Compositor;
    use openscreen_compositor::config::Cfg;
    #[cfg(windows)]
    use openscreen_compositor::d3d::Backend;
    use openscreen_compositor::d3d::Gpu;
    use openscreen_compositor::frame_geometry::{live_params_from_scene, webcam_is_real};
    use openscreen_compositor::pipeline::ClipSource;
    use openscreen_compositor::scene::Scene;

    // Drain autoreleased Objective-C objects on macOS worker threads.
    // SAFETY: guard dropped at scope exit in LIFO order.
    let _pool = unsafe { openscreen_compositor::autorelease::FramePool::new() };
    let _ = crate::scene_assets::ensure_onnx_runtime_env();

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let gpu = Gpu::create_auto(false)?;
    #[cfg(windows)]
    let gpu = match Gpu::create_backend(Backend::Hardware, false) {
        Ok(g) => g,
        Err(_) => Gpu::create_backend(Backend::Cpu, false)?,
    };

    let (norm_w, norm_h) = Compositor::normalize_render_size(out_w, out_h);
    let comp = Compositor::new_sized(&gpu, norm_w, norm_h)?;

    let clips: Vec<ClipSource> = scene_desc
        .clips
        .iter()
        .map(|c| ClipSource {
            screen: c.screen_path.clone(),
            webcam: c.webcam_path.clone(),
            source_start_sec: c.source_start_sec,
            source_end_sec: c.source_end_sec,
            webcam_offset_sec: c.webcam_offset_sec,
            has_audio: false,
        })
        .collect();

    let json = serde_json::to_string(scene_desc)?;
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
    comp.set_scene(Some(scene));

    let indices = ruler_times_to_frame_indices(doc, ruler_times, fps);
    // SAFETY: `gpu`, `comp`, `cfg`, and `clips` are valid and initialized on this thread.
    let rendered = unsafe {
        openscreen_compositor::timeline_walk::render_frames(
            &clips,
            &gpu,
            &comp,
            &cfg,
            fps.max(1) as i32,
            &indices,
        )?
    };

    let mut by_index: HashMap<u64, (u32, u32, Vec<u8>)> = HashMap::with_capacity(rendered.len());
    for frame in rendered {
        let index = frame.index;
        let encoded = frame.to_jpeg(max_width)?;
        by_index.insert(index, encoded);
    }

    let mut out = Vec::with_capacity(ruler_times.len());
    for (&sec, &idx) in ruler_times.iter().zip(indices.iter()) {
        if let Some((width, height, jpeg)) = by_index.get(&idx) {
            out.push(ExtractedFrame {
                sec,
                width: *width,
                height: *height,
                jpeg: jpeg.clone(),
            });
        }
    }
    Ok(out)
}

#[cfg(not(feature = "compositor-bridge"))]
fn render_with_ffmpeg_fallback(
    doc: &AxcutDocument,
    ruler_times: &[f64],
    max_width: u32,
) -> Result<Vec<ExtractedFrame>> {
    use openscreen_core::timeline::{
        locate_virtual_position, resolve_native_position, resolve_playback_segments,
    };

    let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
    let mut out = Vec::with_capacity(ruler_times.len());

    for &sec in ruler_times {
        let clamped_sec = if sec.is_finite() { sec.max(0.0) } else { 0.0 };
        let (asset_id, source_sec) = if let Some(pos) =
            resolve_native_position(clamped_sec, &visible, &doc.timeline.clips)
        {
            (pos.clip.asset_id, pos.source_time_sec)
        } else if let Some(pos) = locate_virtual_position(&doc.timeline.clips, clamped_sec) {
            (pos.clip.asset_id, pos.source_time_sec)
        } else {
            bail!("No clip covers ruler time {clamped_sec:.2}s");
        };

        let asset = doc
            .assets
            .iter()
            .find(|a| a.id == asset_id)
            .ok_or_else(|| anyhow::anyhow!("Missing asset \"{asset_id}\" for frame extraction"))?;
        let resolved = settings_store::resolve_bundled_asset_path(&asset.original_path);
        let mut extracted = extract_video_file_frames(Path::new(&resolved), &[source_sec], max_width)?;
        if let Some(mut frame) = extracted.pop() {
            frame.sec = sec;
            out.push(frame);
        }
    }
    Ok(out)
}

/// Extract real still JPEG frames from a local video file at each timestamp in `times`
/// using FFmpeg (`image2pipe` + `mjpeg`).
///
/// Scales down to at most `max_width` pixels wide when `max_width > 0` (never upscales).
/// Returns an explicit error if the file is missing, FFmpeg is unavailable, or FFmpeg
/// cannot decode a valid frame.
pub fn extract_video_file_frames(
    path: &Path,
    times: &[f64],
    max_width: u32,
) -> Result<Vec<ExtractedFrame>> {
    if !path.is_file() {
        bail!("Video file not found: {}", path.display());
    }
    if times.is_empty() {
        return Ok(Vec::new());
    }
    let ffmpeg = resolve_ffmpeg()?;

    let mut out = Vec::with_capacity(times.len());
    for &t in times {
        let seek_sec = if t.is_finite() { t.max(0.0) } else { 0.0 };
        let jpeg = run_ffmpeg_extract_single(&ffmpeg, path, seek_sec, max_width)?;
        let (width, height) = jpeg_dimensions(&jpeg).with_context(|| {
            format!(
                "FFmpeg returned invalid JPEG bytes at {seek_sec:.3}s for {}",
                path.display()
            )
        })?;
        out.push(ExtractedFrame {
            sec: seek_sec,
            width,
            height,
            jpeg,
        });
    }
    Ok(out)
}

fn run_ffmpeg_extract_single(
    ffmpeg: &Path,
    path: &Path,
    seek_sec: f64,
    max_width: u32,
) -> Result<Vec<u8>> {
    let mut cmd = Command::new(ffmpeg);
    settings_store::configure_hidden_command(&mut cmd);
    cmd.args([
        "-hide_banner",
        "-nostdin",
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-ss",
        &format!("{seek_sec:.6}"),
        "-i",
    ])
    .arg(path)
    .args(["-frames:v", "1"]);

    if max_width > 0 {
        cmd.args(["-vf", &format!("scale='min({max_width},iw)':-2")]);
    }

    cmd.args(["-q:v", "4", "-f", "image2pipe", "-vcodec", "mjpeg", "-"]);

    let out = cmd
        .output()
        .with_context(|| format!("Failed to spawn FFmpeg to extract frame from {}", path.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!(
            "FFmpeg failed to extract frame at {seek_sec:.3}s from {}: {}",
            path.display(),
            if stderr.is_empty() {
                format!("exit status {}", out.status)
            } else {
                stderr
            }
        );
    }
    if out.stdout.len() < 4 || out.stdout[0] != 0xff || out.stdout[1] != 0xd8 {
        bail!(
            "FFmpeg produced no frame at {seek_sec:.3}s for {} (timestamp may be past EOF)",
            path.display()
        );
    }
    Ok(out.stdout)
}

fn jpeg_dimensions(jpeg: &[u8]) -> Result<(u32, u32)> {
    let reader = image::ImageReader::new(Cursor::new(jpeg))
        .with_guessed_format()
        .context("failed to inspect extracted image header")?;
    let dims = reader
        .into_dimensions()
        .context("failed to read extracted JPEG dimensions")?;
    Ok(dims)
}

fn resolve_ffmpeg() -> Result<PathBuf> {
    settings_store::resolve_ffmpeg_executable()
        .or_else(settings_store::find_ffmpeg_binary)
        .ok_or_else(|| anyhow::anyhow!("FFmpeg binary not found; cannot extract video frames"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contact_sheet::frame_times;

    fn sample_doc_with_trim_and_speed() -> AxcutDocument {
        let mut doc = openscreen_core::document::create_empty_document(
            "fe_test",
            "Frame Extract Test",
            "2026-12-26T00:00:00Z",
        );
        doc.assets.push(
            serde_json::from_value(serde_json::json!({
                "id": "a1",
                "kind": "video",
                "label": "demo.mp4",
                "originalPath": "/nonexistent/demo.mp4",
                "durationSec": 10.0,
                "video": { "width": 1920, "height": 1080, "fps": 60.0 }
            }))
            .unwrap(),
        );
        doc.timeline.clips.push(
            serde_json::from_value(serde_json::json!({
                "id": "c1",
                "assetId": "a1",
                "sourceStartSec": 0.0,
                "sourceEndSec": 10.0,
                "timelineStartSec": 0.0,
                "timelineEndSec": 10.0,
                "origin": "user"
            }))
            .unwrap(),
        );
        // Trim [2..4] (2s removed) and 2x speed on [4..8] (4s -> 2s programme):
        //   ruler 0.0 -> prog 0.0 (frame 0 @ 60fps)
        //   ruler 1.0 -> prog 1.0 (frame 60)
        //   ruler 6.0 -> prog 2.0 + (6-4)/2 = 3.0 (frame 180)
        //   ruler 10.0 -> prog 2.0 + 2.0 + 2.0 = 6.0 (last_index = 359)
        doc.timeline
            .trim_ranges
            .push(openscreen_core::document::AxcutTrimRange {
                id: "t1".into(),
                asset_id: "a1".into(),
                clip_id: Some("c1".into()),
                start_sec: 2.0,
                end_sec: 4.0,
                reason: "cut".into(),
                origin: openscreen_core::document::RegionOrigin::User,
            });
        doc.legacy_editor = Some(serde_json::json!({
            "speedRegions": [
                { "id": "s1", "clipId": "c1", "startMs": 4000, "endMs": 8000, "speed": 2.0 }
            ]
        }));
        doc
    }

    #[test]
    fn frame_times_to_frame_indices_respects_trims_speeds_and_end_clamp() {
        let doc = sample_doc_with_trim_and_speed();
        assert_eq!(ruler_end_sec(&doc), 10.0);

        let times = frame_times(10.0, Some(&[0.0, 1.0, 6.0, 10.0]), 4, None, None);
        let indices = ruler_times_to_frame_indices(&doc, &times, 60);
        assert_eq!(indices, vec![0, 60, 180, 359]);

        // Unclamped end timestamp (past ruler end) clamps cleanly to last frame index 359.
        let clamped = ruler_times_to_frame_indices(&doc, &[99.0], 60);
        assert_eq!(clamped, vec![359]);
    }

    #[test]
    fn honest_error_on_missing_video_file_and_missing_project_media() {
        let missing = std::env::temp_dir().join("openscreen-definitely-does-not-exist-99999.mp4");
        let err = extract_video_file_frames(&missing, &[0.5], DEFAULT_FRAME_WIDTH)
            .expect_err("missing file must error, never fabricate frames");
        assert!(
            err.to_string().contains("not found"),
            "unexpected error message: {err}"
        );

        let doc = sample_doc_with_trim_and_speed();
        let proj_err = render_project_frames(&doc, &[0.5], DEFAULT_FRAME_WIDTH)
            .expect_err("missing project source media must error");
        assert!(
            proj_err.to_string().contains("Missing source media"),
            "unexpected project error: {proj_err}"
        );
    }

    #[test]
    fn ffmpeg_extracts_real_jpeg_frames_when_available() {
        let Ok(ffmpeg) = resolve_ffmpeg() else {
            return;
        };
        let dir = std::env::temp_dir().join(format!(
            "openscreen-fe-ffmpeg-{}-{}",
            std::process::id(),
            openscreen_core::store::next_unique_id("t")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mp4 = dir.join("synthetic.mp4");

        // Generate a tiny 1-second 320x180 test video with FFmpeg itself.
        let mut gen = Command::new(&ffmpeg);
        settings_store::configure_hidden_command(&mut gen);
        let status = gen
            .args([
                "-hide_banner",
                "-nostdin",
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=320x180:d=1:r=30",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&mp4)
            .status();
        if !status.is_ok_and(|s| s.success()) || !mp4.is_file() {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }

        let frames = extract_video_file_frames(&mp4, &[0.1, 0.5], 160).unwrap();
        assert_eq!(frames.len(), 2);
        for f in &frames {
            assert_eq!(&f.jpeg[0..2], &[0xff, 0xd8], "must be real JPEG bytes");
            assert_eq!(f.width, 160);
            assert_eq!(f.height, 90);
        }

        // Also verify `render_project_frames` on a project pointing to that real video file.
        let mut doc = openscreen_core::document::create_empty_document(
            "fe_proj",
            "Proj Frames",
            "2026-12-26T00:00:00Z",
        );
        doc.assets.push(
            serde_json::from_value(serde_json::json!({
                "id": "a1",
                "kind": "video",
                "label": "synthetic.mp4",
                "originalPath": mp4.to_string_lossy().into_owned(),
                "durationSec": 1.0,
                "video": { "width": 320, "height": 180, "fps": 30.0 }
            }))
            .unwrap(),
        );
        doc.timeline.clips.push(
            serde_json::from_value(serde_json::json!({
                "id": "c1",
                "assetId": "a1",
                "sourceStartSec": 0.0,
                "sourceEndSec": 1.0,
                "timelineStartSec": 0.0,
                "timelineEndSec": 1.0,
                "origin": "user"
            }))
            .unwrap(),
        );
        let proj_frames = render_project_frames(&doc, &[0.2, 0.6], 160).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(proj_frames.len(), 2);
        assert_eq!(proj_frames[0].sec, 0.2);
        assert_eq!(proj_frames[1].sec, 0.6);
        assert!(proj_frames.iter().all(|f| f.jpeg.starts_with(&[0xff, 0xd8]) && f.width <= 160));
    }
}
