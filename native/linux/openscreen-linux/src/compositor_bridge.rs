//! True Zero-Copy Linux SSOT Live Preview Bridge (`Preview == Export`).
//!
//! Drives `openscreen_app::openscreen_compositor::compositor::Compositor` directly on a dedicated
//! background worker thread using in-process `pipeline_linux::Decoder` (ZERO `ffmpeg` CLI
//! subprocesses for main editor live preview):
//!
//! - **Path A (Real Vulkan GPU hosts with `VK_KHR_external_memory_fd` + `VK_EXT_external_memory_dma_buf`)**:
//!   4-slot `Arc<ExportableStaging>` DMA-BUF ring via `Compositor::copy_rt_to_dmabuf` ->
//!   `DRM_FORMAT_ABGR8888` (`AB24`) + `DRM_FORMAT_MOD_LINEAR` + premultiplied RGBA8 ->
//!   GTK4 `DmabufTextureBuilder::build_with_release_func` holding a [`DmabufStagingLease`].
//!   Automatically downgrades permanently to Path B on unsupported drivers or frame-0 GTK reject.
//! - **Path B (`llvmpipe`/lavapipe, Xvfb, or drivers lacking `ABGR8888/LINEAR` import)**:
//!   `Compositor::compose_frame` + `Compositor::readback_direct` -> [`SharedRgbaBytes`] ->
//!   `gdk4::MemoryTexture` (`R8g8b8a8Premultiplied`) — still 100% SSOT `Preview == Export`
//!   (3D Zoom, 3D Cursor, Motion Blur, Off-Menu `shader_effects`, Device Frames, Webcam Cutout,
//!   Blur/Mosaic Annotations, and Captions).
//! - **Zero-FFmpeg Live Edits**: Re-composes from cached decoded frames when only scene settings
//!   change (sliders, zoom focus, PiP anchor, wallpaper, annotations, shaders).
//! - **0 Hz Idle & Export Pause (`LIN-P0-3` / `EXP-P0-1`)**: Parks cleanly on `Condvar` when idle
//!   or paused during export.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use openscreen_app::openscreen_compositor::compositor::{Compositor, ExportableStaging};
use openscreen_app::openscreen_compositor::config::Cfg;
use openscreen_app::openscreen_compositor::cursor::CursorTrack;
use openscreen_app::openscreen_compositor::d3d::{Backend, Gpu};
use openscreen_app::openscreen_compositor::ffi::AVFrame;
use openscreen_app::openscreen_compositor::frame_geometry::{
    live_params_from_scene, webcam_is_real, FootageQuad,
};
use openscreen_app::openscreen_compositor::pipeline_linux::Decoder;
use openscreen_app::openscreen_compositor::scene::Scene;
use openscreen_app::scene_assets::{
    ensure_onnx_runtime_env, resolve_scene_asset_path, resolve_scene_assets_for_document,
};
use openscreen_core::audio_live::project_doc_raw_to_programme_sec;
use openscreen_core::document::AxcutDocument;
use openscreen_core::perf_telemetry::PerfTelemetry;
use openscreen_core::scene::{
    build_scene_description, clip_camera, resolve_visible_clips, SceneOutput,
};
use openscreen_core::timeline::resolve_native_position;

use crate::gpu_surface::{DRM_FORMAT_ABGR8888, DRM_FORMAT_MOD_LINEAR};

/// Maximum live preview render width/height (crisp HiDPI 1080p cap for fast composition).
const MAX_PREVIEW_W: u32 = 1920;
const MAX_PREVIEW_H: u32 = 1080;
const MIN_PREVIEW_W: u32 = 160;
const MIN_PREVIEW_H: u32 = 90;

/// Number of `ExportableStaging` DMA-BUF slots in the lock-free lease ring.
/// 4 slots cover: GTK front texture + swapchain in-flight + unread mailbox + worker active write.
const DMABUF_RING_CAPACITY: usize = 4;

/// Settle delay before running full-quality motion blur / segmentation refine pass after scrub.
const SCRUB_SETTLE_REFINE_DELAY: Duration = Duration::from_millis(28);

/// Short wake interval while async Off-Menu WGSL shaders are compiling on paused preview.
const SHADER_FX_POLL_INTERVAL: Duration = Duration::from_millis(30);
const SHADER_FX_WATCH_WINDOW: Duration = Duration::from_secs(6);

/// Maximum sequential `Decoder::next()` steps during continuous playback before falling back to seek.
const MAX_SEQUENTIAL_PLAYBACK_STEPS: usize = 16;

/// Zero-copy `AsRef<[u8]>` handle backed by a composited RGBA8 frame's `Arc<Vec<u8>>`,
/// enabling `glib::Bytes::from_owned` -> `gdk4::MemoryTexture` with zero byte clones.
#[derive(Debug, Clone)]
pub struct SharedRgbaBytes(pub Arc<Vec<u8>>);

impl AsRef<[u8]> for SharedRgbaBytes {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

/// Ownership lease handed into GTK4's `DmabufTextureBuilder::build_with_release_func` closure.
///
/// Guarantees BOTH:
/// 1. The worker ring never overwrites this DMA-BUF slot while GTK/GSK/Wayland holds the texture
///    (`Arc::strong_count(&slot) > 1`).
/// 2. `ExportableStaging::drop` (`drop(wgpu::Buffer)` -> `vkFreeMemory` -> `close(fd)`) ALWAYS
///    executes BEFORE `Arc<Gpu>` can drop the underlying `wgpu::Device` / `VkDevice` (Rust drops
///    struct fields strictly in declaration order).
#[derive(Clone)]
pub struct DmabufStagingLease {
    staging: Arc<ExportableStaging>,
    _gpu: Arc<Gpu>,
}

impl DmabufStagingLease {
    #[inline]
    pub fn fd(&self) -> RawFd {
        self.staging.fd
    }

    #[inline]
    pub fn size(&self) -> u64 {
        self.staging.size
    }
}

impl fmt::Debug for DmabufStagingLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmabufStagingLease")
            .field("fd", &self.staging.fd)
            .field("size", &self.staging.size)
            .finish()
    }
}

/// Composited RGBA8 premultiplied frame transport payload.
#[derive(Debug)]
pub enum CompositedFramePayload {
    /// Path A: zero-copy Vulkan linear DMA-BUF (`DRM_FORMAT_ABGR8888` + `DRM_FORMAT_MOD_LINEAR`).
    Dmabuf {
        lease: DmabufStagingLease,
        stride: u32,
        fourcc: u32,
        modifier: u64,
    },
    /// Path B: tightly packed `width * 4` premultiplied RGBA8 bytes (`llvmpipe`/Xvfb/fallback).
    RgbaCpu { rgba: Arc<Vec<u8>> },
}

/// Complete SSOT frame produced by `openscreen_compositor::Compositor` for GTK4 presentation.
#[derive(Debug)]
pub struct CompositedFrame {
    pub width: u32,
    pub height: u32,
    pub scene_w: u32,
    pub scene_h: u32,
    pub seq: u64,
    pub timeline_sec: f64,
    pub footage_quad: Option<FootageQuad>,
    pub has_webcam: bool,
    pub payload: CompositedFramePayload,
}

impl CompositedFrame {
    #[inline]
    pub fn is_dmabuf(&self) -> bool {
        matches!(self.payload, CompositedFramePayload::Dmabuf { .. })
    }
}

/// Compute even-aligned preview render dimensions preserving `(scene_w, scene_h)` aspect ratio
/// while matching the physical GTK stage allocation (`stage * scale_factor`, capped at 1080p).
pub fn compute_preview_render_size(
    stage_w: i32,
    stage_h: i32,
    scale_factor: i32,
    scene_w: u32,
    scene_h: u32,
) -> (u32, u32) {
    let sw = scene_w.max(2) as f64;
    let sh = scene_h.max(2) as f64;
    let aspect = (sw / sh).clamp(0.2, 5.0);

    let sf = scale_factor.clamp(1, 4) as f64;
    let avail_w = if stage_w > 32 {
        (stage_w as f64 * sf).min(MAX_PREVIEW_W as f64)
    } else {
        1280.0
    };
    let avail_h = if stage_h > 32 {
        (stage_h as f64 * sf).min(MAX_PREVIEW_H as f64)
    } else {
        720.0
    };

    let (fit_w, fit_h) = if avail_w / avail_h > aspect {
        let h = avail_h.min(sh.min(MAX_PREVIEW_H as f64));
        (h * aspect, h)
    } else {
        let w = avail_w.min(sw.min(MAX_PREVIEW_W as f64));
        (w, w / aspect)
    };

    let w = (fit_w.round() as u32).clamp(MIN_PREVIEW_W, MAX_PREVIEW_W);
    let h = (fit_h.round() as u32).clamp(MIN_PREVIEW_H, MAX_PREVIEW_H);
    Compositor::normalize_render_size(w, h)
}

/// Resolve the cursor telemetry sidecar path for a screen recording, checking all 3 canonical
/// naming conventions (`<video>.cursor.json`, `<stem>.cursor.json` via `with_extension`, and
/// `<parent>/<stem>.cursor.json`) matching `openscreen_app::scene_assets`, plus a fallback when
/// only `<video>.pointer.json` exists (Hyprland painted-in system-cursor takes) by returning
/// `<video>.cursor.json` so `CursorTrack::load` loads `.pointer.json` with `painted_in = true`.
pub(crate) fn resolve_cursor_sidecar_path(screen_file: &str) -> Option<String> {
    let p = Path::new(screen_file);
    let direct_cursor = format!("{screen_file}.cursor.json");
    let mut candidates = vec![
        PathBuf::from(&direct_cursor),
        p.with_extension("cursor.json"),
    ];
    if let (Some(parent), Some(stem)) = (p.parent(), p.file_stem().and_then(|s| s.to_str())) {
        candidates.push(parent.join(format!("{stem}.cursor.json")));
    }
    if let Some(found) = candidates.into_iter().find(|cand| cand.is_file()) {
        return Some(found.to_string_lossy().into_owned());
    }
    if Path::new(&format!("{screen_file}.pointer.json")).is_file() {
        return Some(direct_cursor);
    }
    None
}

/// Shared SSOT cursor telemetry loader & smoother mirroring Export
/// (`compositor::timeline_walk::walk_timeline`):
/// - Keeps cursor telemetry loaded even when `!scene.cursor.show` so Auto-Focus Zoom and
///   9:16 `formatFollowCursor` keep tracking the cursor while `cfg.cursor = false` hides the
///   rendered pointer.
/// - Applies `raw.turned()` for 180° rotated clips (`clip_scene.screen_turned()`).
/// - Smooths with `smoothed_with_breaks(smoothing, &breaks)` so trim/clip cut springs restart
///   identically to Export.
#[derive(Default)]
struct PreviewCursorState {
    loaded_screen: Option<String>,
    raw_cursor: Option<CursorTrack>,
    active_key: Option<(String, bool, Vec<u32>, u32)>,
}

impl PreviewCursorState {
    fn reset(&mut self) {
        self.loaded_screen = None;
        self.raw_cursor = None;
        self.active_key = None;
    }

    fn sync_for_clip(
        &mut self,
        comp: &Compositor,
        screen_file: &str,
        full_scene: Option<&Scene>,
        clip_index: usize,
        clip_turned: bool,
    ) {
        let screen_changed = self.loaded_screen.as_deref() != Some(screen_file);
        if screen_changed {
            self.raw_cursor = resolve_cursor_sidecar_path(screen_file)
                .and_then(|path| CursorTrack::load(&path, 0.0, 24.0 * 3600.0).ok());
            self.loaded_screen = Some(screen_file.to_owned());
            self.active_key = None;
        }
        let smoothing = full_scene.map(|s| s.cursor.smoothing).unwrap_or(0.0);
        let breaks: Vec<f32> = full_scene
            .and_then(|s| s.cursor_breaks(clip_index))
            .map(|b| b.active_set().to_vec())
            .unwrap_or_default();
        let breaks_bits: Vec<u32> = breaks.iter().map(|b| b.to_bits()).collect();
        let want_key = (
            screen_file.to_owned(),
            clip_turned,
            breaks_bits,
            smoothing.to_bits(),
        );
        if self.active_key.as_ref() != Some(&want_key) {
            if let Some(ref raw) = self.raw_cursor {
                let oriented = if clip_turned {
                    raw.turned()
                } else {
                    raw.clone()
                };
                let track = oriented.smoothed_with_breaks(smoothing, &breaks);
                comp.set_cursor(track);
            } else {
                comp.clear_cursor();
            }
            self.active_key = Some(want_key);
        }
    }
}

/// Build the canonical `Scene` and `Cfg` for Linux Live Preview, identical to Export
/// (`openscreen_app::native_export`) so `Preview == Export` by construction.
pub fn build_preview_scene_and_cfg(
    doc: &AxcutDocument,
    width: u32,
    height: u32,
    fps: f64,
) -> Result<(Scene, Cfg, u32)> {
    build_preview_scene_and_cfg_with_credit(doc, width, height, fps, false)
}

/// Build the canonical `Scene` and `Cfg` for Linux Live Preview, optionally augmenting a clone
/// with the "Made with OpenScreen" end credit without mutating `doc` (`#1702`).
pub fn build_preview_scene_and_cfg_with_credit(
    doc: &AxcutDocument,
    width: u32,
    height: u32,
    fps: f64,
    export_credit: bool,
) -> Result<(Scene, Cfg, u32)> {
    let effective_doc = crate::ui_state::effective_export_doc(doc, export_credit);
    let mut scene_desc = build_scene_description(
        effective_doc.as_ref(),
        SceneOutput {
            width,
            height,
            fps: Some(fps.max(1.0)),
        },
    );
    resolve_scene_assets_for_document(effective_doc.as_ref(), &mut scene_desc);
    let json = serde_json::to_string(&scene_desc)?;
    let scene = Scene::from_json(&json)?;
    let mut cfg = Cfg::c8();
    cfg.cursor = scene.cursor.show;
    cfg.bg_blur = scene.effects.blur;
    let full_mblur_n = if scene.effects.motion_blur > 0.01 {
        8
    } else {
        1
    };
    cfg.mblur_n = full_mblur_n;
    Ok((scene, cfg, full_mblur_n))
}

/// Resolve active `Scene` clip index and source window `(clip_index, source_start_sec, source_end_sec)`.
fn scene_clip_window_from_position(
    pos: Option<&openscreen_core::timeline::NativePosition>,
    fallback_clip: &openscreen_core::document::AxcutClip,
) -> (usize, f64, f64) {
    if let Some(p) = pos {
        let s0 = p.clip.source_start_sec;
        let s1 = p
            .clip
            .source_end_sec
            .unwrap_or(s0 + (p.clip.timeline_end_sec - p.clip.timeline_start_sec).max(0.1));
        return (p.clip_index, s0, s1);
    }
    let s0 = fallback_clip.source_start_sec;
    let s1 = fallback_clip.source_end_sec.unwrap_or(
        s0 + (fallback_clip.timeline_end_sec - fallback_clip.timeline_start_sec).max(0.1),
    );
    (0, s0, s1)
}

/// Resolve preview screen decode target `(screen_decode_sec, screen_bucket)`.
/// Static freeze-hold clips (`clip.is_synth_speech()`) hold a single cloned frame across their
/// entire duration (`freeze_*.mp4`). Pinning ONLY screen decode to `t = 0.0` (bucket `0`) keeps
/// `reuse_screen == true` on every scrub tick (0 ms CPU decode even on legacy 1-keyframe files)
/// while keeping real `source_time_sec` for camera (`wt`), cursor, captions, and animations.
fn preview_screen_decode_target(
    clip: &openscreen_core::document::AxcutClip,
    source_time_sec: f64,
    approx_fps: f64,
) -> (f64, i64) {
    if clip.is_synth_speech() {
        (0.0, 0)
    } else {
        (
            source_time_sec,
            (source_time_sec.max(0.0) * approx_fps).round() as i64,
        )
    }
}

/// Synchronously render a single composited RGBA8 frame for `doc` at `timeline_sec` using the
/// exact same `compositor_bridge` scene-sync, clip-window, cursor, and `Compositor::compose_frame`
/// pipeline as [`AsyncCompositorWorker`]. Used by Linux CI `Preview == Export` pixel-parity tests.
pub fn render_document_frame_rgba(
    doc: &AxcutDocument,
    timeline_sec: f64,
    width: u32,
    height: u32,
) -> Result<Option<(u32, u32, Vec<u8>)>> {
    let _ = ensure_onnx_runtime_env();
    let gpu = Gpu::create_auto(false)?;
    render_document_frame_rgba_with_gpu(&gpu, doc, timeline_sec, width, height)
}

/// Same as [`render_document_frame_rgba`], reusing a caller-provided Vulkan [`Gpu`].
pub fn render_document_frame_rgba_with_gpu(
    gpu: &Gpu,
    doc: &AxcutDocument,
    timeline_sec: f64,
    width: u32,
    height: u32,
) -> Result<Option<(u32, u32, Vec<u8>)>> {
    let visible = resolve_visible_clips(doc);
    let pos = resolve_native_position(timeline_sec, &visible, &doc.timeline.clips);
    let (clip, source_time_sec) = match pos.as_ref() {
        Some(p) => (p.clip.clone(), p.source_time_sec),
        None => match doc.timeline.clips.first() {
            Some(c) => (c.clone(), c.source_start_sec),
            None => return Ok(None),
        },
    };
    let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) else {
        return Ok(None);
    };
    let screen_file = resolve_scene_asset_path(&asset.original_path);
    if !Path::new(&screen_file).is_file() {
        return Ok(None);
    }

    let (norm_w, norm_h) = Compositor::normalize_render_size(width, height);
    let comp = Compositor::new_sized(gpu, norm_w, norm_h)?;
    // Blocking shader compile guarantees deterministic single-frame output matching export.
    comp.set_shader_fx_blocking(true);

    let mut sdec = Decoder::open(&screen_file, gpu)?;
    // SAFETY: `sdec` lives strictly on this thread for the duration of this call.
    let (fps, sf) = unsafe {
        let fps = sdec.fps().clamp(1.0, 240.0);
        let (screen_decode_sec, _) = preview_screen_decode_target(&clip, source_time_sec, fps);
        let frame = sdec.seek_to_or_last(screen_decode_sec)?;
        (fps, frame)
    };
    if sf.is_null() {
        return Ok(None);
    }

    let camera = clip_camera(asset, &clip);
    let cam_file = camera
        .map(|c| resolve_scene_asset_path(c.path))
        .filter(|p| webcam_is_real(p, &screen_file) && Path::new(p).is_file());
    let mut wdec_opt = cam_file.as_deref().and_then(|p| Decoder::open(p, gpu).ok());
    let wf: *const AVFrame = if let Some(wdec) = wdec_opt.as_mut() {
        let offset_sec = camera.map_or(0.0, |c| c.offset_ms as f64 / 1000.0);
        let wt = (source_time_sec - offset_sec).max(0.0);
        // SAFETY: `wdec` lives strictly on this thread across `compose_frame`.
        let frame = unsafe { wdec.seek_to_or_last(wt)? };
        if frame.is_null() {
            std::ptr::null()
        } else {
            frame as *const AVFrame
        }
    } else {
        std::ptr::null()
    };
    let has_webcam = !wf.is_null();

    let (full_scene, cfg, _) = build_preview_scene_and_cfg(doc, norm_w, norm_h, fps)?;
    let (clip_idx, win_s0, win_s1) = scene_clip_window_from_position(pos.as_ref(), &clip);
    let clip_scene = full_scene.for_clip_window(clip_idx, win_s0, win_s1);
    let clip_turned = clip_scene.screen_turned();
    let mut lp = live_params_from_scene(&full_scene);
    lp.has_webcam = has_webcam;
    comp.set_live_params(lp);
    comp.set_scene(Some(clip_scene));

    let mut cursor_state = PreviewCursorState::default();
    cursor_state.sync_for_clip(
        &comp,
        &screen_file,
        Some(&full_scene),
        clip_idx,
        clip_turned,
    );

    let programme_t = project_doc_raw_to_programme_sec(doc, timeline_sec);
    comp.set_timeline_time(Some(source_time_sec as f32));
    comp.set_programme_time(Some(programme_t as f32));
    comp.set_cursor_time(Some(source_time_sec as f32));
    comp.set_has_webcam(has_webcam);

    let frame_idx = (source_time_sec * fps).round().max(0.0) as f32;
    // SAFETY: `sf` and `wf` belong to `sdec` / `wdec_opt`, both alive across `compose_frame`.
    let out = unsafe {
        comp.compose_frame(sf as *const AVFrame, wf, frame_idx, &cfg)?;
        comp.readback_direct()?
    };
    Ok(Some(out))
}

/// Returns `true` when `doc` has at least one clip, a non-solid wallpaper (image or gradient,
/// NOT `#hex`), and an active `wallpaperMotion` (`drift`, `aurora`, or `waves`).
pub fn doc_has_animated_wallpaper(doc: &AxcutDocument) -> bool {
    if doc.timeline.clips.is_empty() {
        return false;
    }
    let le = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
    let wp = le
        .and_then(|m| m.get("wallpaper"))
        .and_then(|v| v.as_str())
        .unwrap_or(openscreen_core::scene::DEFAULT_WALLPAPER)
        .trim();
    if wp.starts_with('#') {
        return false;
    }
    let motion = le
        .and_then(|m| m.get("wallpaperMotion"))
        .and_then(|v| v.as_str())
        .unwrap_or("none")
        .trim();
    matches!(
        motion.to_ascii_lowercase().as_str(),
        "drift" | "aurora" | "waves"
    )
}

/// Convert raw timeline seconds to programme seconds (accounting for trims and speed regions).
pub fn raw_to_programme_sec(doc: &AxcutDocument, raw_sec: f64) -> f64 {
    project_doc_raw_to_programme_sec(doc, raw_sec)
}

/// Resolve the programme time passed to `Compositor::set_programme_time`:
/// - While playing OR scrubbing, ALWAYS tracks `project_doc_raw_to_programme_sec` (1:1 Export parity).
/// - While paused (`!playing && !scrubbing`), honors `anim_override_sec` when provided so animated
///   wallpapers smoothly continue drifting while paused.
pub fn resolve_effective_programme_time(
    doc: &AxcutDocument,
    timeline_sec: f64,
    playing: bool,
    scrubbing: bool,
    anim_override_sec: Option<f64>,
) -> f64 {
    if playing || scrubbing {
        return project_doc_raw_to_programme_sec(doc, timeline_sec);
    }
    anim_override_sec.unwrap_or_else(|| project_doc_raw_to_programme_sec(doc, timeline_sec))
}

/// Latest-target request sent by the GTK main thread to [`AsyncCompositorWorker`].
#[derive(Clone)]
struct CompositorWorkerRequest {
    timeline_sec: f64,
    pub anim_override_sec: Option<f64>,
    playing: bool,
    scrubbing: bool,
    vp_w: u32,
    vp_h: u32,
    scene_w: u32,
    scene_h: u32,
    scene_gen: u64,
    doc_update: Option<Arc<AxcutDocument>>,
}

struct MailboxInner {
    gen: u64,
    clear_seq: u64,
    req: Option<CompositorWorkerRequest>,
    pending_doc: Option<Arc<AxcutDocument>>,
}

/// Coalescing latest-target mailbox with zero-CPU pause (`EXP-P0-1`) and instant re-compose wakeup.
struct LatestTargetMailbox {
    inner: Mutex<MailboxInner>,
    cvar: Condvar,
    submitted_gen: AtomicU64,
    stop: AtomicBool,
    paused: AtomicBool,
}

impl LatestTargetMailbox {
    fn new() -> Self {
        Self {
            inner: Mutex::new(MailboxInner {
                gen: 0,
                clear_seq: 0,
                req: None,
                pending_doc: None,
            }),
            cvar: Condvar::new(),
            submitted_gen: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(false),
        }
    }

    fn submit(&self, mut req: CompositorWorkerRequest) -> u64 {
        let doc_upd = req.doc_update.take();
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.gen = g.gen.saturating_add(1);
        g.req = Some(req);
        if let Some(doc) = doc_upd {
            g.pending_doc = Some(doc);
        }
        let gen_now = g.gen;
        self.submitted_gen.store(gen_now, Ordering::Release);
        drop(g);
        if !self.paused.load(Ordering::Acquire) {
            self.cvar.notify_one();
        }
        gen_now
    }

    fn request_clear(&self) -> u64 {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.gen = g.gen.saturating_add(1);
        g.clear_seq = g.clear_seq.saturating_add(1);
        g.req = None;
        g.pending_doc = None;
        let gen_now = g.gen;
        self.submitted_gen.store(gen_now, Ordering::Release);
        drop(g);
        if !self.paused.load(Ordering::Acquire) {
            self.cvar.notify_one();
        }
        gen_now
    }

    fn wake_for_recompose(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.req.is_some() {
            g.gen = g.gen.saturating_add(1);
            let gen_now = g.gen;
            self.submitted_gen.store(gen_now, Ordering::Release);
            drop(g);
            if !self.paused.load(Ordering::Acquire) {
                self.cvar.notify_one();
            }
        }
    }

    fn wake_for_scene_rebuild(&self, scene_gen: u64) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(req) = g.req.as_mut() {
            req.scene_gen = scene_gen;
            g.gen = g.gen.saturating_add(1);
            let gen_now = g.gen;
            self.submitted_gen.store(gen_now, Ordering::Release);
            drop(g);
            if !self.paused.load(Ordering::Acquire) {
                self.cvar.notify_one();
            }
        }
    }

    fn submitted_gen(&self) -> u64 {
        self.submitted_gen.load(Ordering::Acquire)
    }

    fn set_paused(&self, paused: bool) {
        let prev = self.paused.swap(paused, Ordering::AcqRel);
        if prev != paused {
            let _g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            self.cvar.notify_all();
        }
    }

    fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        let _g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.cvar.notify_all();
    }

    fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn wait_for_next(
        &self,
        last_gen: u64,
        last_clear_seq: u64,
        timeout: Option<Duration>,
    ) -> WaitOutcome {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.stop.load(Ordering::Acquire) {
                return WaitOutcome::Stopped;
            }
            if self.paused.load(Ordering::Acquire) {
                g = self.cvar.wait(g).unwrap_or_else(|e| e.into_inner());
                continue;
            }
            if g.clear_seq != last_clear_seq {
                let clear_seq = g.clear_seq;
                let gen_now = g.gen;
                return WaitOutcome::Cleared {
                    gen: gen_now,
                    clear_seq,
                };
            }
            if g.gen != last_gen {
                if let Some(req) = g.req.clone() {
                    let doc = g.pending_doc.take();
                    return WaitOutcome::Request {
                        gen: g.gen,
                        req,
                        doc,
                    };
                }
            }
            match timeout {
                Some(dur) => {
                    let (ng, res) = self
                        .cvar
                        .wait_timeout(g, dur)
                        .unwrap_or_else(|e| e.into_inner());
                    g = ng;
                    if res.timed_out()
                        && g.gen == last_gen
                        && g.clear_seq == last_clear_seq
                        && !self.paused.load(Ordering::Acquire)
                    {
                        return WaitOutcome::Timeout;
                    }
                }
                None => {
                    g = self.cvar.wait(g).unwrap_or_else(|e| e.into_inner());
                }
            }
        }
    }
}

enum WaitOutcome {
    Stopped,
    Cleared {
        gen: u64,
        clear_seq: u64,
    },
    Request {
        gen: u64,
        req: CompositorWorkerRequest,
        doc: Option<Arc<AxcutDocument>>,
    },
    Timeout,
}

/// Bounded LRU pool of open `pipeline_linux::Decoder`s (separate instances for screen & webcam
/// so opening a webcam clip can never evict the active screen decoder).
struct DecoderPool {
    cap: usize,
    decoders: HashMap<String, Decoder>,
    order: VecDeque<String>,
}

impl DecoderPool {
    fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            decoders: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get_or_open(&mut self, path: &str, gpu: &Gpu) -> Result<&mut Decoder> {
        if !self.decoders.contains_key(path) {
            while self.decoders.len() >= self.cap {
                let Some(oldest) = self.order.pop_front() else {
                    break;
                };
                self.decoders.remove(&oldest);
            }
            let dec = Decoder::open(path, gpu)?;
            self.decoders.insert(path.to_owned(), dec);
            self.order.push_back(path.to_owned());
        } else if let Some(pos) = self.order.iter().position(|k| k == path) {
            self.order.remove(pos);
            self.order.push_back(path.to_owned());
        }
        self.decoders
            .get_mut(path)
            .ok_or_else(|| anyhow::anyhow!("decoder missing from pool for {path}"))
    }

    fn clear(&mut self) {
        self.decoders.clear();
        self.order.clear();
    }
}

enum AcquireSlotOutcome {
    Slot(Arc<ExportableStaging>),
    Unsupported,
    Busy,
}

/// Quad-buffered Vulkan DMA-BUF staging ring using `Arc::strong_count` leases.
#[derive(Default)]
struct DmabufStagingRing {
    slots: Vec<Arc<ExportableStaging>>,
    stride: u32,
    total_bytes: u64,
    next_idx: usize,
}

impl DmabufStagingRing {
    fn clear(&mut self) {
        self.slots.clear();
        self.stride = 0;
        self.total_bytes = 0;
        self.next_idx = 0;
    }

    fn acquire(&mut self, comp: &Compositor) -> AcquireSlotOutcome {
        let (stride, total_bytes) = comp.rt_dmabuf_layout();
        if stride == 0 || total_bytes == 0 {
            return AcquireSlotOutcome::Unsupported;
        }
        if self.stride != stride || self.total_bytes != total_bytes {
            // Existing leases held by GTK stay alive in GTK's release closure until dropped.
            self.slots.clear();
            self.stride = stride;
            self.total_bytes = total_bytes;
            self.next_idx = 0;
        }

        let len = self.slots.len();
        for offset in 0..len {
            let idx = (self.next_idx + offset) % len;
            if Arc::strong_count(&self.slots[idx]) == 1 {
                self.next_idx = (idx + 1) % len.max(1);
                return AcquireSlotOutcome::Slot(Arc::clone(&self.slots[idx]));
            }
        }

        if self.slots.len() < DMABUF_RING_CAPACITY {
            let Some(staging) = comp.create_exportable_staging(total_bytes) else {
                return AcquireSlotOutcome::Unsupported;
            };
            let arc = Arc::new(staging);
            let out = Arc::clone(&arc);
            self.slots.push(arc);
            self.next_idx = self.slots.len() % DMABUF_RING_CAPACITY;
            return AcquireSlotOutcome::Slot(out);
        }

        AcquireSlotOutcome::Busy
    }
}

/// Advance or seek a `pipeline_linux::Decoder` cleanly:
/// - Reuses `cur_frame()` immediately when paused/editing at the same frame bucket (ZERO decode!).
/// - Pumps sequential `next()` during forward playback within a 0.35s window.
/// - Falls back to `seek_to_or_last` on seeks, scrubs, or loop/clip jumps.
///
/// # Safety
/// Caller must ensure `dec` is exclusively owned on the worker thread and the returned
/// `*mut AVFrame` is only dereferenced before the next call to `dec`.
unsafe fn decode_linux_frame(
    dec: &mut Decoder,
    target_sec: f64,
    playing: bool,
    scrubbing: bool,
    can_reuse_current: bool,
) -> Result<(f64, *mut AVFrame, bool)> {
    let fps = dec.fps().clamp(1.0, 240.0);
    let frame_dur = 1.0 / fps;
    let cur = dec.cur_frame();
    if !cur.is_null() {
        let cur_t = dec.cur_time_sec();
        if can_reuse_current || (target_sec - cur_t).abs() <= frame_dur * 0.45 {
            return Ok((fps, cur, true));
        }
        if playing && !scrubbing && target_sec > cur_t && (target_sec - cur_t) < 0.35 {
            let mut last_valid = cur;
            let mut steps = 0usize;
            while dec.cur_time_sec() < target_sec - frame_dur * 0.45
                && steps < MAX_SEQUENTIAL_PLAYBACK_STEPS
            {
                let nf = dec.next()?;
                if nf.is_null() {
                    break;
                }
                last_valid = nf;
                steps += 1;
            }
            if !last_valid.is_null() && (target_sec - dec.cur_time_sec()).abs() <= frame_dur * 1.5 {
                return Ok((fps, last_valid, false));
            }
        }
    }
    let frame = dec.seek_to_or_last(target_sec)?;
    Ok((fps, frame, false))
}

/// Worker-private GPU + decoder + compositor runtime state (initialized lazily on first readable clip).
struct WorkerState {
    gpu: Option<Arc<Gpu>>,
    comp: Option<Compositor>,
    gpu_init_failed: bool,
    screen_pool: DecoderPool,
    webcam_pool: DecoderPool,
    dmabuf_ring: DmabufStagingRing,
    cursor_state: PreviewCursorState,
    active_doc: Option<Arc<AxcutDocument>>,
    full_scene: Option<Scene>,
    cfg: Cfg,
    full_mblur_n: u32,
    synced_scene_gen: u64,
    synced_export_credit: bool,
    synced_size: (u32, u32),
    synced_clip_idx: Option<usize>,
    synced_clip_turned: bool,
    last_screen_decoded: Option<(String, i64)>,
    last_cam_decoded: Option<(String, i64)>,
    frame_seq: u64,
    shader_fx_watch_until: Option<Instant>,
}

impl WorkerState {
    fn new() -> Self {
        Self {
            gpu: None,
            comp: None,
            gpu_init_failed: false,
            screen_pool: DecoderPool::new(3),
            webcam_pool: DecoderPool::new(2),
            dmabuf_ring: DmabufStagingRing::default(),
            cursor_state: PreviewCursorState::default(),
            active_doc: None,
            full_scene: None,
            cfg: Cfg::c8(),
            full_mblur_n: 1,
            synced_scene_gen: 0,
            synced_export_credit: false,
            synced_size: (0, 0),
            synced_clip_idx: None,
            synced_clip_turned: false,
            last_screen_decoded: None,
            last_cam_decoded: None,
            frame_seq: 0,
            shader_fx_watch_until: None,
        }
    }

    fn reset_project(&mut self) {
        self.screen_pool.clear();
        self.webcam_pool.clear();
        self.cursor_state.reset();
        self.active_doc = None;
        self.full_scene = None;
        self.synced_scene_gen = 0;
        self.synced_export_credit = false;
        self.synced_clip_idx = None;
        self.synced_clip_turned = false;
        self.last_screen_decoded = None;
        self.last_cam_decoded = None;
        self.shader_fx_watch_until = None;
        if let Some(comp) = self.comp.as_ref() {
            comp.clear_cursor();
            comp.set_scene(None);
        }
    }

    fn ensure_gpu_and_compositor(
        &mut self,
        w: u32,
        h: u32,
        mailbox: &Arc<LatestTargetMailbox>,
        available: &Arc<AtomicBool>,
    ) -> Result<()> {
        if self.gpu_init_failed {
            bail!("Vulkan/lavapipe compositor unavailable on this host");
        }
        let (norm_w, norm_h) = Compositor::normalize_render_size(w, h);
        if self.gpu.is_none() {
            let _ = ensure_onnx_runtime_env();
            match Gpu::create_auto(false) {
                Ok(g) => {
                    self.gpu = Some(Arc::new(g));
                }
                Err(err) => {
                    eprintln!("[compositor-bridge-linux] Gpu::create_auto failed: {err:#}");
                    self.gpu_init_failed = true;
                    available.store(false, Ordering::Release);
                    return Err(err);
                }
            }
        }
        let gpu = self.gpu.as_ref().expect("gpu initialized");
        match self.comp.take() {
            Some(comp) => {
                if comp.render_size() != (norm_w, norm_h) {
                    let resized = comp.resized(norm_w, norm_h)?;
                    self.comp = Some(resized);
                    self.synced_size = (0, 0);
                    self.synced_clip_idx = None;
                    self.dmabuf_ring.clear();
                } else {
                    self.comp = Some(comp);
                }
            }
            None => {
                let comp = match Compositor::new_sized(gpu, norm_w, norm_h) {
                    Ok(c) => c,
                    Err(err) => {
                        eprintln!(
                            "[compositor-bridge-linux] Compositor::new_sized failed: {err:#}"
                        );
                        self.gpu_init_failed = true;
                        available.store(false, Ordering::Release);
                        return Err(err);
                    }
                };
                // Never stall live preview on WGSL compilation; `shader_fx_landed()` re-composes.
                comp.set_shader_fx_blocking(false);
                let mb_cb = Arc::clone(mailbox);
                comp.set_segmentation_mask_ready_callback(Some(Arc::new(move || {
                    mb_cb.wake_for_recompose();
                })));
                self.comp = Some(comp);
                self.synced_size = (0, 0);
                self.synced_clip_idx = None;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn compose_request(
        &mut self,
        req: &CompositorWorkerRequest,
        is_refine_pass: bool,
        mailbox: &Arc<LatestTargetMailbox>,
        available: &Arc<AtomicBool>,
        dmabuf_disabled: &Arc<AtomicBool>,
        export_credit: &Arc<AtomicBool>,
        perf: &PerfTelemetry,
    ) -> Result<Option<CompositedFrame>> {
        let t_start = Instant::now();
        let Some(doc) = self.active_doc.clone() else {
            return Ok(None);
        };
        let visible = resolve_visible_clips(&doc);
        let pos = resolve_native_position(req.timeline_sec, &visible, &doc.timeline.clips);
        let (clip, source_time_sec) = match pos.as_ref() {
            Some(p) => (p.clip.clone(), p.source_time_sec),
            None => match doc.timeline.clips.first() {
                Some(c) => (c.clone(), c.source_start_sec),
                None => return Ok(None),
            },
        };
        let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) else {
            return Ok(None);
        };
        let screen_file = resolve_scene_asset_path(&asset.original_path);
        if !Path::new(&screen_file).is_file() {
            return Ok(None);
        }

        let (norm_w, norm_h) = Compositor::normalize_render_size(req.vp_w, req.vp_h);
        self.ensure_gpu_and_compositor(norm_w, norm_h, mailbox, available)?;
        let gpu = Arc::clone(self.gpu.as_ref().expect("gpu initialized"));

        let sdec = self.screen_pool.get_or_open(&screen_file, &gpu)?;
        let approx_fps = unsafe { sdec.fps().clamp(1.0, 240.0) };
        let (screen_decode_sec, screen_bucket) =
            preview_screen_decode_target(&clip, source_time_sec, approx_fps);
        let reuse_screen = self
            .last_screen_decoded
            .as_ref()
            .is_some_and(|(p, b)| p == &screen_file && *b == screen_bucket);

        // SAFETY: `sdec` lives in `screen_pool` (separate from `webcam_pool`) and stays alive
        // through `compose_frame`.
        let (fps, sf, screen_cache_hit) = unsafe {
            decode_linux_frame(
                sdec,
                screen_decode_sec,
                req.playing,
                req.scrubbing && !is_refine_pass && !clip.is_synth_speech(),
                reuse_screen,
            )?
        };
        if sf.is_null() {
            return Ok(None);
        }
        self.last_screen_decoded = Some((screen_file.clone(), screen_bucket));

        let camera = clip_camera(asset, &clip);
        let cam_file = camera
            .map(|c| resolve_scene_asset_path(c.path))
            .filter(|p| webcam_is_real(p, &screen_file) && Path::new(p).is_file());
        let wf: *const AVFrame = if let Some(ref cam_path) = cam_file {
            if let Ok(wdec) = self.webcam_pool.get_or_open(cam_path, &gpu) {
                let offset_sec = camera.map_or(0.0, |c| c.offset_ms as f64 / 1000.0);
                let wt = (source_time_sec - offset_sec).max(0.0);
                let cam_fps = unsafe { wdec.fps().clamp(1.0, 240.0) };
                let cam_bucket = (wt * cam_fps).round() as i64;
                let reuse_cam = self
                    .last_cam_decoded
                    .as_ref()
                    .is_some_and(|(p, b)| p == cam_path && *b == cam_bucket);
                // SAFETY: `wdec` lives in `webcam_pool` and stays alive through `compose_frame`.
                match unsafe {
                    decode_linux_frame(
                        wdec,
                        wt,
                        req.playing,
                        req.scrubbing && !is_refine_pass,
                        reuse_cam,
                    )
                } {
                    Ok((_, frame, _)) if !frame.is_null() => {
                        self.last_cam_decoded = Some((cam_path.clone(), cam_bucket));
                        frame as *const AVFrame
                    }
                    _ => std::ptr::null(),
                }
            } else {
                std::ptr::null()
            }
        } else {
            self.last_cam_decoded = None;
            std::ptr::null()
        };
        let has_webcam = !wf.is_null();

        let comp = self.comp.as_ref().expect("compositor initialized");
        let credit_now = export_credit.load(Ordering::Acquire);
        let need_scene_sync = self.synced_scene_gen != req.scene_gen
            || self.synced_size != (norm_w, norm_h)
            || self.synced_export_credit != credit_now;
        if need_scene_sync {
            let (scene, cfg, full_mblur_n) =
                build_preview_scene_and_cfg_with_credit(&doc, norm_w, norm_h, fps, credit_now)?;
            let mut lp = live_params_from_scene(&scene);
            lp.has_webcam = has_webcam;
            comp.set_live_params(lp);
            self.shader_fx_watch_until = if !scene.shader_effects.is_empty() {
                Some(Instant::now() + SHADER_FX_WATCH_WINDOW)
            } else {
                None
            };
            self.cfg = cfg;
            self.full_mblur_n = full_mblur_n;
            self.full_scene = Some(scene);
            self.synced_scene_gen = req.scene_gen;
            self.synced_export_credit = credit_now;
            self.synced_size = (norm_w, norm_h);
            self.synced_clip_idx = None;
        }

        let (clip_idx, win_s0, win_s1) = scene_clip_window_from_position(pos.as_ref(), &clip);
        if self.synced_clip_idx != Some(clip_idx) {
            if let Some(full) = self.full_scene.as_ref() {
                let clip_scene = full.for_clip_window(clip_idx, win_s0, win_s1);
                self.synced_clip_turned = clip_scene.screen_turned();
                comp.set_scene(Some(clip_scene));
                self.synced_clip_idx = Some(clip_idx);
            }
        }

        let _ = comp.shader_fx_landed();
        self.cursor_state.sync_for_clip(
            comp,
            &screen_file,
            self.full_scene.as_ref(),
            clip_idx,
            self.synced_clip_turned,
        );

        let fast_scrub = req.scrubbing && !is_refine_pass;
        comp.set_segmentation_scrubbing(fast_scrub);
        let mut frame_cfg = self.cfg.clone();
        frame_cfg.mblur_n = if fast_scrub { 1 } else { self.full_mblur_n };

        let programme_t = resolve_effective_programme_time(
            &doc,
            req.timeline_sec,
            req.playing,
            req.scrubbing,
            req.anim_override_sec,
        );
        comp.set_timeline_time(Some(source_time_sec as f32));
        comp.set_programme_time(Some(programme_t as f32));
        comp.set_cursor_time(Some(source_time_sec as f32));
        comp.set_has_webcam(has_webcam);

        let frame_idx = (source_time_sec * fps).round().max(0.0) as f32;
        // SAFETY: `sf` and `wf` come from `screen_pool` and `webcam_pool`, both kept intact here.
        unsafe {
            comp.compose_frame(sf as *const AVFrame, wf, frame_idx, &frame_cfg)?;
        }
        let footage_quad = comp.footage_quad();
        let (out_w, out_h) = comp.render_size();

        // Path A (Real Vulkan GPU with DMA-BUF export) -> auto-downgrade cleanly to Path B.
        let use_dmabuf =
            gpu.backend == Backend::Hardware && !dmabuf_disabled.load(Ordering::Acquire);
        let payload = if use_dmabuf {
            match self.dmabuf_ring.acquire(comp) {
                AcquireSlotOutcome::Slot(staging) => {
                    let (stride, _) = comp.rt_dmabuf_layout();
                    // SAFETY: `staging` has `Arc::strong_count == 2` (ring + local) and is not
                    // exposed to GTK until `wait_submission` finishes.
                    let copy_res = unsafe { comp.copy_rt_to_dmabuf(&staging) };
                    match copy_res {
                        Ok(sub_idx) => {
                            comp.wait_submission(sub_idx);
                            CompositedFramePayload::Dmabuf {
                                lease: DmabufStagingLease {
                                    staging,
                                    _gpu: Arc::clone(&gpu),
                                },
                                stride,
                                fourcc: DRM_FORMAT_ABGR8888,
                                modifier: DRM_FORMAT_MOD_LINEAR,
                            }
                        }
                        Err(err) => {
                            eprintln!(
                                "[compositor-bridge-linux] copy_rt_to_dmabuf failed, falling back to RGBA readback: {err:#}"
                            );
                            dmabuf_disabled.store(true, Ordering::Release);
                            self.dmabuf_ring.clear();
                            let (_, _, rgba) = unsafe { comp.readback_direct()? };
                            CompositedFramePayload::RgbaCpu {
                                rgba: Arc::new(rgba),
                            }
                        }
                    }
                }
                AcquireSlotOutcome::Unsupported => {
                    dmabuf_disabled.store(true, Ordering::Release);
                    let (_, _, rgba) = unsafe { comp.readback_direct()? };
                    CompositedFramePayload::RgbaCpu {
                        rgba: Arc::new(rgba),
                    }
                }
                AcquireSlotOutcome::Busy => {
                    // Transient backpressure while GTK holds all 4 slots: deliver Path B without stalling.
                    let (_, _, rgba) = unsafe { comp.readback_direct()? };
                    CompositedFramePayload::RgbaCpu {
                        rgba: Arc::new(rgba),
                    }
                }
            }
        } else {
            // Path B: `llvmpipe`/lavapipe/Xvfb or unsupported DMA-BUF driver — still 100% SSOT!
            let (_, _, rgba) = unsafe { comp.readback_direct()? };
            CompositedFramePayload::RgbaCpu {
                rgba: Arc::new(rgba),
            }
        };

        self.frame_seq = self.frame_seq.saturating_add(1);
        let is_hw = gpu.backend == Backend::Hardware;
        let backend_tag = match (&payload, is_hw) {
            (CompositedFramePayload::Dmabuf { .. }, _) => "vulkan-dmabuf-ssot",
            (CompositedFramePayload::RgbaCpu { .. }, true) => "vulkan-readback-ssot",
            (CompositedFramePayload::RgbaCpu { .. }, false) => "lavapipe-ssot",
        };
        perf.record_video_decode_with_backend(
            t_start.elapsed().as_secs_f64() * 1000.0,
            screen_cache_hit,
            fast_scrub,
            Some(is_hw),
            Some(backend_tag),
        );

        Ok(Some(CompositedFrame {
            width: out_w,
            height: out_h,
            scene_w: req.scene_w.max(2),
            scene_h: req.scene_h.max(2),
            seq: self.frame_seq,
            timeline_sec: req.timeline_sec,
            footage_quad,
            has_webcam,
            payload,
        }))
    }
}

pub type FrameReadyCallback = Arc<dyn Fn() + Send + Sync>;

/// Asynchronous Linux SSOT compositor worker driving `InteractivePreviewStage` without blocking
/// the GTK main thread or spawning `ffmpeg` CLI subprocesses.
pub struct AsyncCompositorWorker {
    mailbox: Arc<LatestTargetMailbox>,
    latest_frame: Arc<Mutex<Option<CompositedFrame>>>,
    has_unread: Arc<AtomicBool>,
    completed_gen: Arc<AtomicU64>,
    scene_gen: AtomicU64,
    has_doc: AtomicBool,
    dmabuf_disabled: Arc<AtomicBool>,
    export_credit: Arc<AtomicBool>,
    available: Arc<AtomicBool>,
    on_frame_ready: Arc<Mutex<Option<FrameReadyCallback>>>,
    join: Option<JoinHandle<()>>,
}

impl AsyncCompositorWorker {
    pub fn spawn(perf: PerfTelemetry) -> Self {
        let mailbox = Arc::new(LatestTargetMailbox::new());
        let latest_frame: Arc<Mutex<Option<CompositedFrame>>> = Arc::new(Mutex::new(None));
        let has_unread = Arc::new(AtomicBool::new(false));
        let completed_gen = Arc::new(AtomicU64::new(0));
        let dmabuf_disabled = Arc::new(AtomicBool::new(false));
        let export_credit = Arc::new(AtomicBool::new(false));
        let available = Arc::new(AtomicBool::new(true));
        let on_frame_ready: Arc<Mutex<Option<FrameReadyCallback>>> = Arc::new(Mutex::new(None));

        let mb_w = Arc::clone(&mailbox);
        let lf_w = Arc::clone(&latest_frame);
        let unread_w = Arc::clone(&has_unread);
        let done_w = Arc::clone(&completed_gen);
        let dmabuf_w = Arc::clone(&dmabuf_disabled);
        let credit_w = Arc::clone(&export_credit);
        let avail_w = Arc::clone(&available);
        let ready_cb_w = Arc::clone(&on_frame_ready);

        let join = std::thread::Builder::new()
            .name("openscreen-linux-compositor".to_string())
            .spawn(move || {
                worker_loop(
                    mb_w, lf_w, unread_w, done_w, dmabuf_w, credit_w, avail_w, ready_cb_w, perf,
                );
            })
            .ok();

        Self {
            mailbox,
            latest_frame,
            has_unread,
            completed_gen,
            scene_gen: AtomicU64::new(1),
            has_doc: AtomicBool::new(false),
            dmabuf_disabled,
            export_credit,
            available,
            on_frame_ready,
            join,
        }
    }

    /// Enable or disable the optional "Made with OpenScreen" end-credit overlay in live preview
    /// without mutating the underlying `AxcutDocument` (`#1702`, Preview == Export SSOT).
    pub fn set_export_credit(&self, enabled: bool) {
        let prev = self.export_credit.swap(enabled, Ordering::AcqRel);
        if prev != enabled {
            let sgen = self.scene_gen.fetch_add(1, Ordering::AcqRel) + 1;
            self.mailbox.wake_for_scene_rebuild(sgen);
        }
    }

    pub fn export_credit(&self) -> bool {
        self.export_credit.load(Ordering::Acquire)
    }

    /// Register a `Send + Sync` wakeup callback invoked whenever the worker publishes a new frame
    /// (ensures paused preview updates immediately when ONNX segmentation or async WGSL shaders land).
    pub fn set_on_frame_ready(&self, cb: Option<FrameReadyCallback>) {
        *self
            .on_frame_ready
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = cb;
    }

    /// Sync a mutated document onto the compositor worker and request an immediate re-compose.
    pub fn sync_document(
        &self,
        doc: &AxcutDocument,
        timeline_sec: f64,
        vp_w: u32,
        vp_h: u32,
        scene_w: u32,
        scene_h: u32,
    ) {
        if doc.timeline.clips.is_empty() {
            self.clear();
            return;
        }
        let sgen = self.scene_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.has_doc.store(true, Ordering::Release);
        self.mailbox.submit(CompositorWorkerRequest {
            timeline_sec,
            anim_override_sec: None,
            playing: false,
            scrubbing: false,
            vp_w: vp_w.max(2),
            vp_h: vp_h.max(2),
            scene_w: scene_w.max(2),
            scene_h: scene_h.max(2),
            scene_gen: sgen,
            doc_update: Some(Arc::new(doc.clone())),
        });
    }

    /// Request composition for `timeline_sec` without re-cloning `AxcutDocument` when the scene
    /// generation has not changed.
    #[allow(clippy::too_many_arguments)]
    pub fn request_frame(
        &self,
        doc: &AxcutDocument,
        timeline_sec: f64,
        vp_w: u32,
        vp_h: u32,
        scene_w: u32,
        scene_h: u32,
        playing: bool,
        scrubbing: bool,
    ) {
        self.request_frame_with_anim_override(
            doc,
            timeline_sec,
            vp_w,
            vp_h,
            scene_w,
            scene_h,
            playing,
            scrubbing,
            None,
        );
    }

    /// Request composition for `timeline_sec`, optionally supplying a paused-only wallpaper
    /// animation time override (`None` is always enforced while `playing || scrubbing`).
    #[allow(clippy::too_many_arguments)]
    pub fn request_frame_with_anim_override(
        &self,
        doc: &AxcutDocument,
        timeline_sec: f64,
        vp_w: u32,
        vp_h: u32,
        scene_w: u32,
        scene_h: u32,
        playing: bool,
        scrubbing: bool,
        anim_override_sec: Option<f64>,
    ) {
        if doc.timeline.clips.is_empty() {
            return;
        }
        let need_doc = !self.has_doc.swap(true, Ordering::AcqRel);
        let sgen = if need_doc {
            self.scene_gen.fetch_add(1, Ordering::AcqRel) + 1
        } else {
            self.scene_gen.load(Ordering::Acquire)
        };
        let eff_override = if playing || scrubbing {
            None
        } else {
            anim_override_sec
        };
        self.mailbox.submit(CompositorWorkerRequest {
            timeline_sec,
            anim_override_sec: eff_override,
            playing,
            scrubbing,
            vp_w: vp_w.max(2),
            vp_h: vp_h.max(2),
            scene_w: scene_w.max(2),
            scene_h: scene_h.max(2),
            scene_gen: sgen,
            doc_update: need_doc.then(|| Arc::new(doc.clone())),
        });
    }

    /// Drop cached frames, active scene, and decoders (called on New Project / empty timeline).
    pub fn clear(&self) {
        self.has_doc.store(false, Ordering::Release);
        self.has_unread.store(false, Ordering::Release);
        *self.latest_frame.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.mailbox.request_clear();
    }

    /// Permanently downgrade from Path A (DMA-BUF) to Path B (`MemoryTexture` RGBA8 readback)
    /// and immediately re-emit the active frame (called if GTK4 lacks `ABGR8888/LINEAR` or rejects frame 0).
    pub fn disable_dmabuf(&self) {
        self.dmabuf_disabled.store(true, Ordering::Release);
        self.has_unread.store(false, Ordering::Release);
        *self.latest_frame.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.mailbox.wake_for_recompose();
    }

    /// Park or resume the compositor worker during offline export (`EXP-P0-1`).
    pub fn set_export_paused(&self, paused: bool) {
        self.mailbox.set_paused(paused);
    }

    pub fn is_export_paused(&self) -> bool {
        self.mailbox.is_paused()
    }

    /// `true` unless Vulkan + lavapipe both failed initialization on this host.
    pub fn is_available(&self) -> bool {
        self.available.load(Ordering::Acquire)
    }

    /// `true` while a submitted compose request is still in-flight or an unread composited frame
    /// is ready to be presented by GTK. Poll BEFORE [`Self::take_latest_frame`].
    pub fn has_pending_work(&self) -> bool {
        if self.mailbox.is_paused() || !self.available.load(Ordering::Acquire) {
            return false;
        }
        self.has_unread.load(Ordering::Acquire)
            || self.completed_gen.load(Ordering::Acquire) < self.mailbox.submitted_gen()
    }

    /// Take the freshest composited frame ready for GTK4 presentation (transfers DMA-BUF lease).
    pub fn take_latest_frame(&self) -> Option<CompositedFrame> {
        self.has_unread.store(false, Ordering::Release);
        self.latest_frame
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
}

impl Drop for AsyncCompositorWorker {
    fn drop(&mut self) {
        self.mailbox.stop();
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn worker_loop(
    mailbox: Arc<LatestTargetMailbox>,
    latest_frame: Arc<Mutex<Option<CompositedFrame>>>,
    has_unread: Arc<AtomicBool>,
    completed_gen: Arc<AtomicU64>,
    dmabuf_disabled: Arc<AtomicBool>,
    export_credit: Arc<AtomicBool>,
    available: Arc<AtomicBool>,
    on_frame_ready: Arc<Mutex<Option<FrameReadyCallback>>>,
    perf: PerfTelemetry,
) {
    let mut state = WorkerState::new();
    let mut last_gen: u64 = 0;
    let mut last_clear_seq: u64 = 0;
    let mut last_req: Option<CompositorWorkerRequest> = None;
    let mut need_refine = false;

    let publish_frame = |frame: CompositedFrame| {
        *latest_frame.lock().unwrap_or_else(|e| e.into_inner()) = Some(frame);
        has_unread.store(true, Ordering::Release);
        let cb = on_frame_ready
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(cb) = cb {
            cb();
        }
    };

    while !mailbox.is_stopped() {
        let now = Instant::now();
        let watching_shader_fx = state
            .shader_fx_watch_until
            .is_some_and(|deadline| now < deadline);
        if !watching_shader_fx {
            state.shader_fx_watch_until = None;
        }
        let timeout = if need_refine {
            Some(SCRUB_SETTLE_REFINE_DELAY)
        } else if watching_shader_fx {
            Some(SHADER_FX_POLL_INTERVAL)
        } else {
            None
        };

        match mailbox.wait_for_next(last_gen, last_clear_seq, timeout) {
            WaitOutcome::Stopped => break,
            WaitOutcome::Cleared { gen, clear_seq } => {
                last_gen = gen;
                last_clear_seq = clear_seq;
                last_req = None;
                need_refine = false;
                state.reset_project();
                *latest_frame.lock().unwrap_or_else(|e| e.into_inner()) = None;
                has_unread.store(false, Ordering::Release);
                completed_gen.store(gen, Ordering::Release);
            }
            WaitOutcome::Request { gen, req, doc } => {
                last_gen = gen;
                if let Some(d) = doc {
                    state.active_doc = Some(d);
                }
                need_refine = req.scrubbing;
                match state.compose_request(
                    &req,
                    false,
                    &mailbox,
                    &available,
                    &dmabuf_disabled,
                    &export_credit,
                    &perf,
                ) {
                    Ok(Some(frame)) => publish_frame(frame),
                    Ok(None) => {}
                    Err(err) => {
                        eprintln!("[compositor-bridge-linux] compose failed: {err:#}");
                    }
                }
                last_req = Some(req);
                completed_gen.store(gen, Ordering::Release);
            }
            WaitOutcome::Timeout => {
                if need_refine {
                    need_refine = false;
                    if let Some(ref req) = last_req {
                        match state.compose_request(
                            req,
                            true,
                            &mailbox,
                            &available,
                            &dmabuf_disabled,
                            &export_credit,
                            &perf,
                        ) {
                            Ok(Some(frame)) => publish_frame(frame),
                            Ok(None) => {}
                            Err(err) => {
                                eprintln!(
                                    "[compositor-bridge-linux] settle refine compose failed: {err:#}"
                                );
                            }
                        }
                    }
                } else if state.comp.as_ref().is_some_and(|c| c.shader_fx_landed()) {
                    if let Some(ref req) = last_req {
                        match state.compose_request(
                            req,
                            true,
                            &mailbox,
                            &available,
                            &dmabuf_disabled,
                            &export_credit,
                            &perf,
                        ) {
                            Ok(Some(frame)) => publish_frame(frame),
                            Ok(None) => {}
                            Err(err) => {
                                eprintln!(
                                    "[compositor-bridge-linux] shader_fx landed re-compose failed: {err:#}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutClip, AxcutShaderEffect,
        AxcutShaderEffectRange, RegionOrigin, ShaderEffectParam, ShaderEffectTarget,
        ShaderEffectValue,
    };

    #[test]
    fn compute_preview_render_size_preserves_aspect_and_caps_even_dimensions() {
        // 16:9 stage on 2x HiDPI caps cleanly at 1920x1080
        let (w, h) = compute_preview_render_size(1200, 700, 2, 3840, 2160);
        assert!(w <= MAX_PREVIEW_W && h <= MAX_PREVIEW_H);
        assert!(w.is_multiple_of(2) && h.is_multiple_of(2));
        assert!(((w as f64 / h as f64) - (16.0 / 9.0)).abs() < 0.03);

        // 9:16 portrait project inside wide stage fits height and stays portrait
        let (pw, ph) = compute_preview_render_size(1000, 600, 1, 1080, 1920);
        assert!(pw < ph);
        assert!(pw.is_multiple_of(2) && ph.is_multiple_of(2));
        assert!(((pw as f64 / ph as f64) - (9.0 / 16.0)).abs() < 0.03);

        // Unallocated stage falls back cleanly to 1280x720
        let (fw, fh) = compute_preview_render_size(0, 0, 1, 1920, 1080);
        assert_eq!((fw, fh), (1280, 720));
    }

    #[test]
    fn latest_target_mailbox_coalesces_pauses_and_wakes_for_recompose() {
        let mb = LatestTargetMailbox::new();
        let req = |t: f64| CompositorWorkerRequest {
            timeline_sec: t,
            anim_override_sec: None,
            playing: false,
            scrubbing: true,
            vp_w: 640,
            vp_h: 360,
            scene_w: 1920,
            scene_h: 1080,
            scene_gen: 1,
            doc_update: None,
        };
        let g1 = mb.submit(req(1.0));
        let g2 = mb.submit(req(2.5));
        assert!(g2 > g1);
        assert_eq!(mb.submitted_gen(), g2);

        match mb.wait_for_next(0, 0, Some(Duration::from_millis(10))) {
            WaitOutcome::Request { gen, req, .. } => {
                assert_eq!(gen, g2);
                assert!((req.timeline_sec - 2.5).abs() < 1e-6);
            }
            _ => panic!("expected coalesced latest request"),
        }

        // `wake_for_recompose` increments generation so paused worker re-composes the active request.
        mb.wake_for_recompose();
        assert!(mb.submitted_gen() > g2);
        match mb.wait_for_next(g2, 0, Some(Duration::from_millis(10))) {
            WaitOutcome::Request { req, .. } => {
                assert!((req.timeline_sec - 2.5).abs() < 1e-6);
            }
            _ => panic!("expected wake_for_recompose request"),
        }

        mb.set_paused(true);
        assert!(mb.is_paused());
        mb.set_paused(false);
        assert!(!mb.is_paused());
        mb.stop();
        assert!(mb.is_stopped());
        assert!(matches!(
            mb.wait_for_next(0, 0, Some(Duration::from_millis(10))),
            WaitOutcome::Stopped
        ));
    }

    #[test]
    fn build_preview_scene_and_cfg_wires_canonical_units_and_offmenu_shader_effects() {
        let mut doc = create_empty_document("ssot_cfg", "SSOT Cfg", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(5.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(5.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 5.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.legacy_editor = Some(serde_json::json!({
            "backgroundBlur": 0.45,
            "motionBlurAmount": 0.35,
            "cursorShow": false,
        }));
        doc.shader_effects = Some(vec![AxcutShaderEffect {
            id: "fx_invert".into(),
            name: "Invert".into(),
            description: "Invert RGB".into(),
            contract: 1,
            code: "fn effect(uv: vec2<f32>) -> vec4<f32> { let c = frame(uv); return vec4<f32>(vec3<f32>(1.0) - c.rgb, c.a); }".into(),
            params: vec![ShaderEffectParam::Number {
                name: "strength".into(),
                label: "Strength".into(),
                default: 1.0,
                min: 0.0,
                max: 1.0,
            }],
            image: None,
            origin: RegionOrigin::Agent,
            cost: None,
        }]);
        doc.shader_effect_ranges = Some(vec![AxcutShaderEffectRange {
            id: "fxr_1".into(),
            start_ms: 0.0,
            end_ms: 5000.0,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            effect_id: "fx_invert".into(),
            values: HashMap::from([("strength".into(), ShaderEffectValue::Number(1.0))]),
            animate: None,
            target: ShaderEffectTarget::Image,
        }]);

        let (scene, cfg, full_mblur_n) =
            build_preview_scene_and_cfg(&doc, 640, 360, 30.0).expect("scene & cfg");
        assert!((cfg.bg_blur - 0.45).abs() < 1e-4);
        assert_eq!(cfg.mblur_n, 8);
        assert_eq!(full_mblur_n, 8);
        assert!(!cfg.cursor);
        assert_eq!(scene.shader_effects.len(), 1);

        // #1702: Live preview honors export_credit via with_made_with_credit without mutating doc.
        let (scene_with_credit, _, _) =
            build_preview_scene_and_cfg_with_credit(&doc, 640, 360, 30.0, true)
                .expect("scene with credit");
        assert!(
            scene_with_credit.annotations.len() > scene.annotations.len(),
            "preview scene with export_credit=true must include synthetic credit annotation"
        );
        assert!(
            doc.annotations.is_empty(),
            "preview export_credit must never mutate the underlying document"
        );
    }

    #[test]
    fn resolve_cursor_sidecar_path_checks_canonical_conventions() {
        let dir = std::env::temp_dir().join(format!(
            "os_linux_cursor_sidecar_{}",
            openscreen_core::store::next_unique_id("c")
        ));
        let _ = std::fs::create_dir_all(&dir);
        let vid = dir.join("take1.mp4");
        let sidecar = dir.join("take1.cursor.json");
        std::fs::write(&vid, b"").expect("write video stub");
        std::fs::write(&sidecar, b"[]").expect("write sidecar");

        let found = resolve_cursor_sidecar_path(&vid.to_string_lossy());
        assert_eq!(found.as_deref(), Some(sidecar.to_string_lossy().as_ref()));

        // Painted-in `.pointer.json` fallback resolves to `<video>.cursor.json` so
        // `CursorTrack::load` loads `.pointer.json` with `painted_in() == true`.
        let painted_vid = dir.join("take2.mp4");
        let painted_ptr = dir.join("take2.mp4.pointer.json");
        std::fs::write(&painted_vid, b"").expect("write painted video stub");
        std::fs::write(
            &painted_ptr,
            r#"{"samples":[{"timeMs":0,"cx":0.3,"cy":0.4},{"timeMs":500,"cx":0.6,"cy":0.7,"interactionType":"click"}]}"#,
        )
        .expect("write pointer sidecar");
        let ptr_path = resolve_cursor_sidecar_path(&painted_vid.to_string_lossy())
            .expect("resolve painted pointer sidecar");
        let track = CursorTrack::load(&ptr_path, 0.0, 2.0).expect("load painted track");
        assert!(track.painted_in());
        assert!(track.at(0.5).is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn animated_wallpaper_gating_and_programme_time_override_parity() {
        let mut doc = create_empty_document("anim_wp", "Anim WP", "2026-01-01T00:00:00Z");
        // Empty timeline never animates.
        assert!(!doc_has_animated_wallpaper(&doc));

        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        // Default wallpaperMotion is "none" -> 0% idle CPU.
        assert!(!doc_has_animated_wallpaper(&doc));

        // Active motion on gradient -> animates!
        doc.legacy_editor = Some(serde_json::json!({
            "wallpaper": "linear-gradient(135deg, #3b82f6, #8b5cf6)",
            "wallpaperMotion": "aurora",
        }));
        assert!(doc_has_animated_wallpaper(&doc));

        // Active motion on image -> animates!
        doc.legacy_editor = Some(serde_json::json!({
            "wallpaper": "/wallpapers/wallpaper1.jpg",
            "wallpaperMotion": "waves",
        }));
        assert!(doc_has_animated_wallpaper(&doc));

        // Solid color background NEVER animates even if wallpaperMotion is set!
        doc.legacy_editor = Some(serde_json::json!({
            "wallpaper": "#16171d",
            "wallpaperMotion": "drift",
        }));
        assert!(!doc_has_animated_wallpaper(&doc));

        // Paused honors anim_override_sec; playing and scrubbing ALWAYS track programme_t (1:1 Export).
        let paused_t = resolve_effective_programme_time(&doc, 3.0, false, false, Some(7.25));
        assert!((paused_t - 7.25).abs() < 1e-6);
        let playing_t = resolve_effective_programme_time(&doc, 3.0, true, false, Some(7.25));
        assert!((playing_t - 3.0).abs() < 1e-6);
        let scrubbing_t = resolve_effective_programme_time(&doc, 3.0, false, true, Some(7.25));
        assert!((scrubbing_t - 3.0).abs() < 1e-6);
        let paused_none = resolve_effective_programme_time(&doc, 3.0, false, false, None);
        assert!((paused_none - 3.0).abs() < 1e-6);
    }

    #[test]
    fn synth_speech_freeze_hold_pins_screen_decode_to_zero_while_camera_and_programme_advance() {
        use openscreen_core::document::{
            InsertedSpeechMeta, InsertedSpeechMode, InsertedWebcamMode,
        };

        let mut doc = create_empty_document("freeze_pin", "Freeze Pin", "2026-01-01T00:00:00Z");
        let normal_clip = AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        };
        let synth_clip = AxcutClip {
            id: "clip_synth_1".into(),
            asset_id: "a_synth".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(22.0),
            timeline_start_sec: 10.0,
            timeline_end_sec: 32.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "Narration".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: Some(InsertedSpeechMeta {
                text: "Inserted narration".into(),
                provider: "narration".into(),
                voice_id: String::new(),
                mode: InsertedSpeechMode::Voice,
                webcam_mode: InsertedWebcamMode::AnimatePip,
                parent_source_asset_id: "a1".into(),
                split_source_sec: 10.0,
                animated_webcam_path: Some("camera-25fps.mp4".into()),
            }),
            sound: None,
        };
        doc.timeline.clips.push(normal_clip.clone());
        doc.timeline.clips.push(synth_clip.clone());

        // Normal clip advances screen decode target & bucket normally.
        assert_eq!(preview_screen_decode_target(&normal_clip, 4.5, 60.0), (4.5, 270));

        // Purple freeze-hold pins ONLY screen decode to (0.0, 0), so `reuse_screen == true`
        // across every scrub tick after frame 0 while camera `wt` and `programme_t` advance.
        let screen_file = "freeze_hold.mp4".to_string();
        let last_screen_decoded = Some((screen_file.clone(), 0_i64));
        let mut prev_prog = -1.0_f64;
        for &src_t in &[0.5, 5.7, 15.0, 21.5] {
            let (screen_decode_sec, screen_bucket) =
                preview_screen_decode_target(&synth_clip, src_t, 60.0);
            assert_eq!((screen_decode_sec, screen_bucket), (0.0, 0));
            let reuse_screen = last_screen_decoded
                .as_ref()
                .is_some_and(|(p, b)| p == &screen_file && *b == screen_bucket);
            assert!(reuse_screen, "screen must reuse cached frame 0 at src_t={src_t}");

            let wt = (src_t - 0.25).max(0.0);
            assert!(wt > 0.0, "camera time must continue advancing");
            let prog = resolve_effective_programme_time(
                &doc,
                synth_clip.timeline_start_sec + src_t,
                false,
                true,
                None,
            );
            assert!(prog > prev_prog, "programme time must advance across freeze hold");
            prev_prog = prog;
        }
    }
}
