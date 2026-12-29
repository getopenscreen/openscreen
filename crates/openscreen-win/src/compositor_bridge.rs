//! Zero-copy Windows compositor live controller (`--features compositor-bridge`).
//!
//! Bridges `ZeroCopyGpuPipeline`'s shared `ID3D11Device` (`Gpu::from_existing`),
//! `openscreen_compositor::pipeline_windows::Decoder` (hardware D3D11VA / software fallback),
//! `openscreen_compositor::compositor::Compositor::compose_frame` + `present_to_surface`, and
//! `openscreen_core::audio_live::MasterAvClock` for direct GPU-to-swapchain
//! playback without CPU frame readback.

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use openscreen_compositor::compositor::Compositor;
use openscreen_compositor::config::Cfg;
use openscreen_compositor::cursor::CursorTrack;
use openscreen_compositor::d3d::{Backend, Gpu};
use openscreen_compositor::ffi::{av_frame_alloc, av_frame_free, AVColorRange, AVFrame};
use openscreen_compositor::frame_geometry::{live_params_from_scene, webcam_is_real};
use openscreen_compositor::pipeline_windows::Decoder;
use openscreen_compositor::scene::Scene;
use openscreen_compositor::surface_target::{
    LiveSurfaceTarget, SurfacePresentOutcome, SwapChainTarget,
};
use openscreen_core::audio_live::{
    project_doc_raw_to_programme_sec, AudioMixerPlan, MasterAvClock,
};
use openscreen_core::document::AxcutDocument;
use openscreen_core::scene::{
    build_scene_description, camera_preview_last_frame, resolve_visible_clips, SceneOutput,
};
use openscreen_core::surface::ViewportRect;
use openscreen_core::timeline::resolve_native_position;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11Device1, ID3D11Device5, ID3D11DeviceContext, ID3D11DeviceContext4,
    ID3D11Fence, ID3D11Query, ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D,
    D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_FENCE_FLAG_SHARED, D3D11_QUERY_DESC, D3D11_QUERY_EVENT, D3D11_RESOURCE_MISC_SHARED,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIResource1, IDXGISwapChain1, DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};

use crate::perf_telemetry::PerfTelemetry;

pub use openscreen_app::scene_assets::{
    ensure_onnx_runtime_env, onnx_segmentation_ready, resolve_cursor_sprite_entries,
    resolve_onnx_runtime_dll, resolve_scene_asset_path, resolve_scene_assets_for_document,
    resolve_scene_assets_in_place, resolve_selfie_segmentation_model,
};

/// Live zero-copy playback session bound to a shared `ID3D11Device`.
pub struct CompositorLiveSession {
    gpu: Gpu,
    compositor: Option<Compositor>,
    clock: MasterAvClock,
    width: u32,
    height: u32,
    cfg: Cfg,
    screen_path: Option<String>,
    screen_decoder: Option<Decoder>,
    webcam_path: Option<String>,
    webcam_decoder: Option<Decoder>,
    cursor_state: PreviewCursorState,
    full_scene: Option<Scene>,
    synced_clip_idx: Option<usize>,
    synced_clip_turned: bool,
    scene_synced: bool,
    has_composed_frame: bool,
    anim_time_override_sec: Option<f64>,
}

/// Resolve the cursor telemetry sidecar path for a screen recording, checking all 3 canonical
/// naming conventions (`<video>.cursor.json`, `<stem>.cursor.json` via `with_extension`, and
/// `<parent>/<stem>.cursor.json`) matching `openscreen_app::scene_assets`.
fn resolve_cursor_sidecar_path(screen_file: &str) -> Option<String> {
    let p = Path::new(screen_file);
    let mut candidates = vec![
        Path::new(&format!("{screen_file}.cursor.json")).to_path_buf(),
        p.with_extension("cursor.json"),
    ];
    if let (Some(parent), Some(stem)) = (p.parent(), p.file_stem().and_then(|s| s.to_str())) {
        candidates.push(parent.join(format!("{stem}.cursor.json")));
    }
    candidates
        .into_iter()
        .find(|cand| cand.is_file())
        .map(|cand| cand.to_string_lossy().into_owned())
}

/// Shared SSOT cursor telemetry loader & smoother for both `CompositorLiveSession` and
/// `AsyncVideoWorker`, mirroring Export (`compositor::timeline_walk::walk_timeline`):
/// - Keeps cursor telemetry loaded even when `!scene.cursor.show` so Auto-Focus Zoom and
///   9:16 `formatFollowCursor` keep following the pointer while only the rendered visual hides
///   (`frame_geometry.rs:3477, 4129`).
/// - Applies `raw.turned()` for 180° rotated clips (`clip_scene.screen_turned()`).
/// - Smooths with `smoothed_with_breaks(smoothing, &breaks)` so trim/clip cut springs restart
///   identically to Export (`timeline_walk.rs:769`).
#[derive(Default)]
struct PreviewCursorState {
    loaded_screen: Option<String>,
    raw_cursor: Option<CursorTrack>,
    active_key: Option<(String, bool, Vec<u32>, u32)>,
}

impl PreviewCursorState {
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

/// Build the canonical `Scene` and `Cfg` for Windows Live Preview, matching Export
/// (`openscreen_app::native_export`) so `Preview == Export` by construction.
fn build_preview_scene_and_cfg(
    doc: &AxcutDocument,
    width: u32,
    height: u32,
    fps: f64,
) -> Result<(Scene, Cfg, u32)> {
    let mut scene_desc = build_scene_description(
        doc,
        SceneOutput {
            width,
            height,
            fps: Some(fps.max(1.0)),
        },
    );
    resolve_scene_assets_for_document(doc, &mut scene_desc);
    let json = serde_json::to_string(&scene_desc)?;
    let scene = Scene::from_json(&json)?;
    let mut cfg = Cfg::c8();
    cfg.cursor = scene.cursor.show;
    cfg.bg_blur = scene.effects.blur;
    let full_mblur_n = if scene.effects.motion_blur > 0.01 { 8 } else { 1 };
    cfg.mblur_n = full_mblur_n;
    Ok((scene, cfg, full_mblur_n))
}

/// Resolve the active `Scene` clip index and source window `(clip_index, source_start_sec, source_end_sec)`
/// directly from `NativePosition` (`resolve_native_position` over `resolve_visible_clips(doc)`),
/// keeping RAW ruler timestamps strictly separate from compressed `seg.timeline_start_sec` (`R20`).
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
    let s1 = fallback_clip
        .source_end_sec
        .unwrap_or(s0 + (fallback_clip.timeline_end_sec - fallback_clip.timeline_start_sec).max(0.1));
    (0, s0, s1)
}

impl CompositorLiveSession {
    pub fn new(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        used_warp_fallback: bool,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let _ = ensure_onnx_runtime_env();
        let backend = if used_warp_fallback {
            Backend::Cpu
        } else {
            Backend::Hardware
        };
        let gpu = Gpu::from_existing(device, context, backend)?;
        let (norm_w, norm_h) = Compositor::normalize_render_size(width, height);
        let compositor = Compositor::new_sized(&gpu, norm_w, norm_h)?;
        Ok(Self {
            gpu,
            compositor: Some(compositor),
            clock: MasterAvClock::default(),
            width: norm_w,
            height: norm_h,
            cfg: Cfg::c8(),
            screen_path: None,
            screen_decoder: None,
            webcam_path: None,
            webcam_decoder: None,
            cursor_state: PreviewCursorState::default(),
            full_scene: None,
            synced_clip_idx: None,
            synced_clip_turned: false,
            scene_synced: false,
            has_composed_frame: false,
            anim_time_override_sec: None,
        })
    }

    pub fn play(&mut self) {
        self.clock.playing = true;
    }

    pub fn pause(&mut self) {
        self.clock.playing = false;
    }

    pub fn is_playing(&self) -> bool {
        self.clock.playing
    }

    pub fn timeline_sec(&self) -> f64 {
        self.clock.timeline_sec
    }

    pub fn render_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn is_scene_synced(&self) -> bool {
        self.scene_synced
    }

    pub fn has_composed_frame(&self) -> bool {
        self.has_composed_frame
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let (norm_w, norm_h) = Compositor::normalize_render_size(width, height);
        if norm_w == self.width && norm_h == self.height {
            return Ok(());
        }
        let Some(comp) = self.compositor.take() else {
            bail!("CompositorLiveSession compositor missing during resize");
        };
        let resized = comp.resized(norm_w, norm_h)?;
        self.compositor = Some(resized);
        self.width = norm_w;
        self.height = norm_h;
        self.scene_synced = false;
        Ok(())
    }

    pub fn sync_document(&mut self, doc: &AxcutDocument, fps: f64) -> Result<()> {
        let Some(comp) = self.compositor.as_ref() else {
            bail!("CompositorLiveSession compositor missing");
        };
        let (scene, cfg, _) = build_preview_scene_and_cfg(doc, self.width, self.height, fps)?;
        let mut lp = live_params_from_scene(&scene);
        lp.has_webcam = self.webcam_decoder.is_some();
        self.cfg = cfg;
        comp.set_live_params(lp);
        self.full_scene = Some(scene);
        self.synced_clip_idx = None;
        self.synced_clip_turned = false;
        self.scene_synced = true;
        Ok(())
    }

    pub fn seek(&mut self, doc: &AxcutDocument, timeline_sec: f64) {
        self.clock.seek(timeline_sec, doc);
        if let Some(comp) = self.compositor.as_ref() {
            comp.reset_segmentation_temporal();
        }
        self.apply_clock_to_compositor(doc);
    }

    pub fn set_anim_time_override(&mut self, anim_sec: Option<f64>) {
        self.anim_time_override_sec = anim_sec;
    }

    pub fn present_to_rtv(
        &mut self,
        doc: &AxcutDocument,
        dt_sec: f64,
        viewport: ViewportRect,
        rtv: ID3D11RenderTargetView,
        swap_chain: Option<IDXGISwapChain1>,
    ) -> Result<(SurfacePresentOutcome, AudioMixerPlan)> {
        let audio_plan = self.clock.advance(dt_sec, doc);
        if !self.scene_synced {
            if let Err(err) = self.sync_document(doc, 60.0) {
                eprintln!("[compositor-bridge] sync_document failed: {err:#}");
            }
        }
        let _ = self.compose_active_frame(doc);
        let Some(comp) = self.compositor.as_ref() else {
            bail!("CompositorLiveSession compositor missing");
        };
        let target = LiveSurfaceTarget::SwapChain(SwapChainTarget {
            width: self.width,
            height: self.height,
            viewport_x: viewport.x,
            viewport_y: viewport.y,
            viewport_w: viewport.width,
            viewport_h: viewport.height,
            rtv: Some(rtv),
            swap_chain,
        });
        let outcome = comp.present_to_surface(&target)?;
        Ok((outcome, audio_plan))
    }

    fn compose_active_frame(&mut self, doc: &AxcutDocument) -> Result<bool> {
        let visible = resolve_visible_clips(doc);
        let pos = resolve_native_position(self.clock.timeline_sec, &visible, &doc.timeline.clips);
        let (clip, source_time_sec) = match pos.as_ref() {
            Some(p) => (p.clip.clone(), p.source_time_sec),
            None => match doc.timeline.clips.first() {
                Some(c) => (c.clone(), c.source_start_sec),
                None => {
                    self.has_composed_frame = false;
                    return Ok(false);
                }
            },
        };
        let (clip_idx, win_s0, win_s1) = scene_clip_window_from_position(pos.as_ref(), &clip);
        if self.synced_clip_idx != Some(clip_idx) {
            if let (Some(comp), Some(full)) = (self.compositor.as_ref(), self.full_scene.as_ref()) {
                let clip_scene = full.for_clip_window(clip_idx, win_s0, win_s1);
                self.synced_clip_turned = clip_scene.screen_turned();
                comp.set_scene(Some(clip_scene));
                comp.reset_segmentation_temporal();
                self.synced_clip_idx = Some(clip_idx);
            }
        }
        let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) else {
            self.has_composed_frame = false;
            return Ok(false);
        };
        let screen_file = resolve_scene_asset_path(&asset.original_path);
        if !Path::new(&screen_file).is_file() {
            self.screen_decoder = None;
            self.screen_path = None;
            self.webcam_decoder = None;
            self.webcam_path = None;
            self.has_composed_frame = false;
            return Ok(false);
        }

        if self.screen_path.as_deref() != Some(screen_file.as_str())
            || self.screen_decoder.is_none()
        {
            self.screen_decoder = Some(unsafe { Decoder::open(&screen_file, &self.gpu)? });
            self.screen_path = Some(screen_file.clone());
        }
        if let Some(comp) = self.compositor.as_ref() {
            let _ = comp.shader_fx_landed();
            self.cursor_state.sync_for_clip(
                comp,
                &screen_file,
                self.full_scene.as_ref(),
                clip_idx,
                self.synced_clip_turned,
            );
        }

        let camera = openscreen_core::scene::clip_camera(asset, &clip);
        let cam_file = camera
            .map(|c| resolve_scene_asset_path(c.path))
            .filter(|p| webcam_is_real(p, &screen_file) && Path::new(p).is_file());
        match cam_file {
            Some(ref cam_path) => {
                if self.webcam_path.as_deref() != Some(cam_path.as_str())
                    || self.webcam_decoder.is_none()
                {
                    self.webcam_decoder = unsafe { Decoder::open(cam_path, &self.gpu).ok() };
                    self.webcam_path = Some(cam_path.clone());
                }
            }
            None => {
                self.webcam_decoder = None;
                self.webcam_path = None;
            }
        }

        let (fps, sf, source_time_sec) = {
            let sdec = self
                .screen_decoder
                .as_mut()
                .expect("screen decoder initialized");
            unsafe {
                let fps = sdec.fps();
                let source_time_sec = camera_preview_last_frame(asset, &clip, fps)
                    .map_or(source_time_sec, |last| source_time_sec.min(last));
                let (screen_decode_sec, _) =
                    preview_screen_decode_target(&clip, source_time_sec, fps);
                let frame = sdec.seek_to_or_last(screen_decode_sec)?;
                (fps, frame, source_time_sec)
            }
        };
        if sf.is_null() {
            self.has_composed_frame = false;
            return Ok(false);
        }

        let wf = if let Some(wdec) = self.webcam_decoder.as_mut() {
            let offset_sec = camera.map_or(0.0, |c| c.offset_ms as f64 / 1000.0);
            let wt = (source_time_sec - offset_sec).max(0.0);
            let frame = unsafe { wdec.seek_to_or_last(wt)? };
            if frame.is_null() {
                sf
            } else {
                frame
            }
        } else {
            sf
        };

        self.apply_clock_to_compositor(doc);
        let Some(comp) = self.compositor.as_ref() else {
            self.has_composed_frame = false;
            return Ok(false);
        };
        comp.set_has_webcam(self.webcam_decoder.is_some());
        let frame_idx = (source_time_sec * fps.max(1.0)).round().max(0.0) as f32;
        unsafe {
            comp.compose_frame(sf as *const _, wf as *const _, frame_idx, &self.cfg)?;
        }
        self.has_composed_frame = true;
        Ok(true)
    }

    fn apply_clock_to_compositor(&self, doc: &AxcutDocument) {
        let Some(comp) = self.compositor.as_ref() else {
            return;
        };
        let t = self.clock.timeline_sec;
        let visible = resolve_visible_clips(doc);
        let source_t = resolve_native_position(t, &visible, &doc.timeline.clips)
            .map(|p| p.source_time_sec as f32);
        let programme_t = self
            .anim_time_override_sec
            .unwrap_or_else(|| project_doc_raw_to_programme_sec(doc, t));
        comp.set_timeline_time(source_t.or(Some(t as f32)));
        comp.set_programme_time(Some(programme_t as f32));
        comp.set_cursor_time(source_t.or(Some(t as f32)));
    }
}

/// Dedicated raw-clip preview request for `ActiveDialog::EditClip` (`#201`), decoded via
/// `AsyncVideoWorker`'s D3D11VA `DecoderPool` and triple-buffered cross-device shared VRAM SRV
/// so Edit Clip scrubbing & playback run at 60–120 FPS with zero UI-thread `ffmpeg.exe` spawns.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipPreviewRequest {
    pub video_path: String,
    pub source_time_sec: f64,
    pub rotation_deg: u16,
    pub pv_w: u32,
    pub pv_h: u32,
}

/// Latest-target request submitted lock-free/sub-microsecond by the Win32 UI thread to the
/// dedicated async video decode & composition worker.
#[derive(Clone)]
pub struct VideoWorkerRequest {
    pub timeline_sec: f64,
    pub anim_override_sec: Option<f64>,
    pub playing: bool,
    pub scrubbing: bool,
    pub vp_w: u32,
    pub vp_h: u32,
    pub scene_gen: u64,
    pub doc_update: Option<Arc<AxcutDocument>>,
    pub clip_preview: Option<ClipPreviewRequest>,
}

/// Latest-target coalescing mailbox: rapid scrub updates overwrite the pending slot in O(1)
/// so the worker always decodes only the freshest mouse target and drops stale intermediates.
/// Also supports a zero-CPU `paused` gate (`EXP-P0-1`) so live preview decoding & GPU composition
/// park cleanly while video/GIF export owns the GPU.
#[derive(Default)]
pub struct LatestTargetMailbox {
    inner: Mutex<(u64, Option<VideoWorkerRequest>, Option<Arc<AxcutDocument>>)>,
    cvar: Condvar,
    stop: AtomicBool,
    paused: AtomicBool,
    release: Mutex<Vec<std::sync::mpsc::Sender<()>>>,
}

impl LatestTargetMailbox {
    pub fn new() -> Self {
        Self::default()
    }

    /// Submit a new target request. Never blocks on decode.
    pub fn submit(&self, mut req: VideoWorkerRequest) -> u64 {
        let doc_upd = req.doc_update.take();
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.0 = g.0.saturating_add(1);
        g.1 = Some(req);
        if let Some(d) = doc_upd {
            g.2 = Some(d);
        }
        let gen_now = g.0;
        drop(g);
        if !self.paused.load(Ordering::Acquire) {
            self.cvar.notify_one();
        }
        gen_now
    }

    /// Pause or resume the background video worker (used by `EXP-P0-1` during export).
    pub fn set_paused(&self, paused: bool) {
        let prev = self.paused.swap(paused, Ordering::AcqRel);
        if prev != paused {
            let _g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            self.cvar.notify_all();
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    /// Ask the worker to close every video it keeps open, and wait until it has.
    fn release_media(&self) {
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let _g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            self.release.lock().unwrap_or_else(|e| e.into_inner()).push(tx);
            self.cvar.notify_all();
        }
        let _ = rx.recv_timeout(Duration::from_secs(2));
    }

    fn take_releases(&self) -> Vec<std::sync::mpsc::Sender<()>> {
        std::mem::take(&mut *self.release.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Wake a paused worker to re-compose the latest submitted target (e.g. immediately after
    /// `SegmentationWorker` lands a new webcam cutout mask while the editor is paused, `#196`).
    pub fn wake_for_recompose(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.1.is_some() {
            g.0 = g.0.saturating_add(1);
            drop(g);
            if !self.paused.load(Ordering::Acquire) {
                self.cvar.notify_one();
            }
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.cvar.notify_all();
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Wait for a generation newer than `last_gen`, or return `None` after `timeout` (for settle refine).
    pub fn wait_for_next(
        &self,
        last_gen: u64,
        timeout: Option<Duration>,
    ) -> Option<(u64, VideoWorkerRequest, Option<Arc<AxcutDocument>>)> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.stop.load(Ordering::Acquire)
                || !self.release.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
            {
                return None;
            }
            if self.paused.load(Ordering::Acquire) {
                // Parked cleanly at 0% CPU while export owns the GPU (`EXP-P0-1`).
                g = self.cvar.wait(g).unwrap_or_else(|e| e.into_inner());
                continue;
            }
            if g.0 != last_gen {
                if let Some(req) = g.1.clone() {
                    let doc = g.2.take();
                    return Some((g.0, req, doc));
                }
            }
            match timeout {
                Some(dur) => {
                    let (ng, res) = self.cvar.wait_timeout(g, dur).unwrap_or_else(|e| e.into_inner());
                    g = ng;
                    if res.timed_out() && g.0 == last_gen && !self.paused.load(Ordering::Acquire) {
                        return None;
                    }
                }
                None => {
                    g = self.cvar.wait(g).unwrap_or_else(|e| e.into_inner());
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct SendHandle(isize);

impl SendHandle {
    fn as_handle(self) -> HANDLE {
        HANDLE(self.0 as *mut c_void)
    }
}

/// Cross-device zero-copy output slot:
/// - `worker_tex` / `worker_rtv` live on the worker thread's **dedicated** `ID3D11Device`.
/// - `ui_tex` / `ui_srv` open the exact same VRAM allocation on the UI `ID3D11Device` via an
///   NT shared handle (`D3D11_RESOURCE_MISC_SHARED_NTHANDLE` -> `OpenSharedResource1`),
///   completely isolating Direct2D's immediate context from background `Compositor`/D3D11VA draws!
struct OutputSlot {
    worker_tex: ID3D11Texture2D,
    worker_rtv: ID3D11RenderTargetView,
    ui_tex: ID3D11Texture2D,
    ui_srv: ID3D11ShaderResourceView,
    width: u32,
    height: u32,
}

impl OutputSlot {
    fn new_shared(
        worker_dev: &ID3D11Device,
        ui_dev: &ID3D11Device,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let w = width.max(2);
        let h = height.max(2);
        let td = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0)
                as u32,
        };
        unsafe {
            let mut wtex = None;
            worker_dev.CreateTexture2D(&td, None, Some(&mut wtex))?;
            let worker_tex =
                wtex.ok_or_else(|| anyhow::anyhow!("CreateTexture2D worker slot failed"))?;
            let mut wrtv = None;
            worker_dev.CreateRenderTargetView(&worker_tex, None, Some(&mut wrtv))?;
            let worker_rtv =
                wrtv.ok_or_else(|| anyhow::anyhow!("CreateRTV worker slot failed"))?;

            let dxgi_res: IDXGIResource1 = worker_tex.cast()?;
            let shared_handle = dxgi_res.CreateSharedHandle(
                None,
                DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0,
                PCWSTR::null(),
            )?;
            let ui_dev1: ID3D11Device1 = ui_dev.cast()?;
            let open_res: windows::core::Result<ID3D11Texture2D> =
                ui_dev1.OpenSharedResource1(shared_handle);
            let _ = CloseHandle(shared_handle);
            let ui_tex = open_res?;

            let mut usrv = None;
            ui_dev.CreateShaderResourceView(&ui_tex, None, Some(&mut usrv))?;
            let ui_srv = usrv.ok_or_else(|| anyhow::anyhow!("CreateSRV ui slot failed"))?;

            Ok(Self {
                worker_tex,
                worker_rtv,
                ui_tex,
                ui_srv,
                width: w,
                height: h,
            })
        }
    }
}

const GENERIC_ALL_ACCESS: u32 = 0x1000_0000;

/// Shared cross-device D3D11.4 GPU fence bridge (`WIN-P0-1`).
///
/// Eliminates the per-frame `Flush() + GetData() + yield_now()` CPU busy-spin:
/// - Worker signals `worker_to_ui` via `ID3D11DeviceContext4::Signal` + async `Flush()` (0 ms CPU wait!).
/// - UI calls `ID3D11DeviceContext4::Wait` before blitting the shared SRV / drawing `EditClip`.
/// - UI signals `ui_to_worker` after `EndDraw()` + `Flush()` so the worker GPU waits before reusing a slot.
struct CrossDeviceFenceBridge {
    ui_wait_fence: Mutex<Option<ID3D11Fence>>,
    ui_done_fence: Mutex<Option<ID3D11Fence>>,
    slot_ready_fence: [AtomicU64; 3],
    clip_slot_ready_fence: [AtomicU64; 3],
    slot_ui_read_fence: [AtomicU64; 3],
    clip_slot_ui_read_fence: [AtomicU64; 3],
    next_ui_done_val: AtomicU64,
    gpu_fence_active: AtomicBool,
}

impl CrossDeviceFenceBridge {
    fn new() -> Self {
        Self {
            ui_wait_fence: Mutex::new(None),
            ui_done_fence: Mutex::new(None),
            slot_ready_fence: [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)],
            clip_slot_ready_fence: [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)],
            slot_ui_read_fence: [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)],
            clip_slot_ui_read_fence: [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)],
            next_ui_done_val: AtomicU64::new(0),
            gpu_fence_active: AtomicBool::new(false),
        }
    }

    fn is_gpu_fence_active(&self) -> bool {
        self.gpu_fence_active.load(Ordering::Acquire)
    }

    fn slot_fence_value(&self, idx: usize, is_clip: bool) -> u64 {
        if idx >= 3 {
            return 0;
        }
        if is_clip {
            self.clip_slot_ready_fence[idx].load(Ordering::Acquire)
        } else {
            self.slot_ready_fence[idx].load(Ordering::Acquire)
        }
    }

    /// Queue a GPU-side cross-device wait on `ui_ctx` so UI sampling executes strictly after the
    /// worker's GPU commands up to `fence_val` complete (0 ms CPU stall!).
    fn wait_ui_gpu(&self, ui_ctx: &ID3D11DeviceContext, fence_val: u64) {
        if fence_val == 0 || !self.is_gpu_fence_active() {
            return;
        }
        let Ok(ui_ctx4) = ui_ctx.cast::<ID3D11DeviceContext4>() else {
            return;
        };
        if let Ok(guard) = self.ui_wait_fence.lock() {
            if let Some(ref fence) = *guard {
                unsafe {
                    let _ = ui_ctx4.Wait(fence, fence_val);
                }
            }
        }
    }

    /// Signal on `ui_ctx` + flush so the worker GPU knows it may safely overwrite the sampled slot(s).
    fn signal_ui_read_complete(
        &self,
        ui_ctx: &ID3D11DeviceContext,
        main_slot: Option<usize>,
        clip_slot: Option<usize>,
    ) {
        if (main_slot.is_none() && clip_slot.is_none()) || !self.is_gpu_fence_active() {
            return;
        }
        let Ok(ui_ctx4) = ui_ctx.cast::<ID3D11DeviceContext4>() else {
            return;
        };
        let fence = match self.ui_done_fence.lock() {
            Ok(g) => g.clone(),
            Err(_) => None,
        };
        let Some(fence) = fence else {
            return;
        };
        let next_val = self.next_ui_done_val.fetch_add(1, Ordering::AcqRel) + 1;
        unsafe {
            if ui_ctx4.Signal(&fence, next_val).is_err() {
                return;
            }
            // Flush BEFORE publishing `next_val` so the worker can never Wait on an unsubmitted Signal.
            ui_ctx.Flush();
        }
        if let Some(idx) = main_slot.filter(|&i| i < 3) {
            self.slot_ui_read_fence[idx].store(next_val, Ordering::Release);
        }
        if let Some(idx) = clip_slot.filter(|&i| i < 3) {
            self.clip_slot_ui_read_fence[idx].store(next_val, Ordering::Release);
        }
    }
}

/// Create a cross-device shared `ID3D11Fence` created on `src_dev` and opened on `dst_dev`.
unsafe fn create_shared_cross_device_fence(
    src_dev: &ID3D11Device,
    dst_dev: &ID3D11Device,
) -> Result<(ID3D11Fence, ID3D11Fence)> {
    let src_dev5: ID3D11Device5 = src_dev.cast()?;
    let dst_dev5: ID3D11Device5 = dst_dev.cast()?;
    let mut src_fence: Option<ID3D11Fence> = None;
    src_dev5.CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut src_fence)?;
    let src_fence = src_fence.ok_or_else(|| anyhow::anyhow!("CreateFence returned None"))?;
    let shared_handle = src_fence.CreateSharedHandle(None, GENERIC_ALL_ACCESS, PCWSTR::null())?;
    let mut dst_fence: Option<ID3D11Fence> = None;
    let open_res = dst_dev5.OpenSharedFence(shared_handle, &mut dst_fence);
    let _ = CloseHandle(shared_handle);
    open_res?;
    let dst_fence = dst_fence.ok_or_else(|| anyhow::anyhow!("OpenSharedFence returned None"))?;
    Ok((src_fence, dst_fence))
}

/// Worker-side GPU synchronization state (`ID3D11Fence` preferred; non-spinning query fallback).
struct WorkerGpuSync {
    fence_mode: Option<WorkerFenceMode>,
    fallback_query: Option<ID3D11Query>,
    next_worker_val: u64,
}

struct WorkerFenceMode {
    worker_ctx4: ID3D11DeviceContext4,
    worker_to_ui: ID3D11Fence,
    ui_to_worker: Option<ID3D11Fence>,
}

impl WorkerGpuSync {
    fn new(
        worker_dev: &ID3D11Device,
        worker_ctx: &ID3D11DeviceContext,
        ui_dev: &ID3D11Device,
        bridge: &CrossDeviceFenceBridge,
    ) -> Result<Self> {
        let fence_mode = unsafe {
            let ctx4_res = worker_ctx.cast::<ID3D11DeviceContext4>();
            let w2u_res = create_shared_cross_device_fence(worker_dev, ui_dev);
            match (ctx4_res, w2u_res) {
                (Ok(worker_ctx4), Ok((worker_to_ui, ui_wait_fence))) => {
                    if let Ok(mut g) = bridge.ui_wait_fence.lock() {
                        *g = Some(ui_wait_fence);
                    }
                    let ui_to_worker = match create_shared_cross_device_fence(ui_dev, worker_dev) {
                        Ok((ui_done_fence, worker_wait_ui)) => {
                            if let Ok(mut g) = bridge.ui_done_fence.lock() {
                                *g = Some(ui_done_fence);
                            }
                            Some(worker_wait_ui)
                        }
                        Err(_) => None,
                    };
                    bridge.gpu_fence_active.store(true, Ordering::Release);
                    Some(WorkerFenceMode {
                        worker_ctx4,
                        worker_to_ui,
                        ui_to_worker,
                    })
                }
                _ => None,
            }
        };

        let fallback_query = if fence_mode.is_none() {
            let qd = D3D11_QUERY_DESC {
                Query: D3D11_QUERY_EVENT,
                MiscFlags: 0,
            };
            let mut q = None;
            unsafe { worker_dev.CreateQuery(&qd, Some(&mut q))? };
            q
        } else {
            None
        };

        Ok(Self {
            fence_mode,
            fallback_query,
            next_worker_val: 0,
        })
    }

    /// Queue a GPU-side wait before reusing `slot_idx` if the UI GPU recently sampled it.
    unsafe fn wait_before_slot_write(
        &self,
        bridge: &CrossDeviceFenceBridge,
        slot_idx: usize,
        is_clip: bool,
    ) {
        let Some(ref fm) = self.fence_mode else {
            return;
        };
        let Some(ref u2w) = fm.ui_to_worker else {
            return;
        };
        if slot_idx >= 3 {
            return;
        }
        let uval = if is_clip {
            bridge.clip_slot_ui_read_fence[slot_idx].load(Ordering::Acquire)
        } else {
            bridge.slot_ui_read_fence[slot_idx].load(Ordering::Acquire)
        };
        if uval > 0 {
            let _ = fm.worker_ctx4.Wait(u2w, uval);
        }
    }

    /// Finalize a worker write into `slot_idx` without CPU busy-spinning:
    /// - D3D11.4 Fence path: GPU `Signal` + non-blocking `Flush()` -> **0 ms CPU stall**!
    /// - Legacy fallback: `D3D11_QUERY_EVENT` with 1 ms sleep backoff (never 100% CPU `yield_now` spin).
    unsafe fn finish_slot_write(
        &mut self,
        worker_ctx: &ID3D11DeviceContext,
        bridge: &CrossDeviceFenceBridge,
        slot_idx: usize,
        is_clip: bool,
    ) {
        worker_ctx.OMSetRenderTargets(None, None);
        if let Some(ref fm) = self.fence_mode {
            self.next_worker_val = self.next_worker_val.saturating_add(1);
            let val = self.next_worker_val;
            if fm.worker_ctx4.Signal(&fm.worker_to_ui, val).is_ok() {
                worker_ctx.Flush();
                if slot_idx < 3 {
                    if is_clip {
                        bridge.clip_slot_ready_fence[slot_idx].store(val, Ordering::Release);
                    } else {
                        bridge.slot_ready_fence[slot_idx].store(val, Ordering::Release);
                    }
                }
                return;
            }
        }
        if let Some(ref query) = self.fallback_query {
            wait_gpu_query_non_spinning(worker_ctx, query);
        } else {
            worker_ctx.Flush();
        }
    }
}

/// Non-spinning legacy fallback ONLY when `ID3D11Device5` / `ID3D11Fence` is unavailable.
unsafe fn wait_gpu_query_non_spinning(ctx: &ID3D11DeviceContext, query: &ID3D11Query) {
    ctx.End(query);
    ctx.Flush();
    let deadline = Instant::now() + Duration::from_millis(250);
    loop {
        let mut done = BOOL(0);
        if ctx
            .GetData(
                query,
                Some((&mut done as *mut BOOL).cast()),
                std::mem::size_of::<BOOL>() as u32,
                D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
            )
            .is_ok()
            && done.as_bool()
        {
            break;
        }
        if Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Estimate GPU VRAM footprint in bytes for a decoded video texture (NV12 = 12 bpp, P010 = 24 bpp).
fn estimate_video_tex_bytes(width: u32, height: u32, format: DXGI_FORMAT) -> usize {
    let px = (width as usize).saturating_mul(height as usize);
    if format == DXGI_FORMAT_NV12 {
        px.saturating_mul(3) / 2
    } else if format == DXGI_FORMAT_P010 {
        px.saturating_mul(3)
    } else {
        px.saturating_mul(4)
    }
    .max(1)
}

struct CachedNv12Entry {
    tex: ID3D11Texture2D,
    tex_w: u32,
    tex_h: u32,
    format: DXGI_FORMAT,
    visible_w: i32,
    visible_h: i32,
    color_range: AVColorRange::Type,
    vram_bytes: usize,
}

/// Pre-composite NV12/P010 GPU GOP texture ring (`WIN-P0-2`).
///
/// Key advantages over the old 96 MB post-composite BGRA cache:
/// - **2.67× more frames per MB** (12 bpp NV12 vs 32 bpp BGRA: 192 MB holds ~61× 1080p frames!).
/// - **Survives `scene_gen` and viewport resize changes**: editing zoom, padding, shadow, cursor,
///   or wallpaper re-composes from cached GPU NV12 VRAM in `< 0.5 ms` with **ZERO FFmpeg decode**!
/// - **Single reusable `present_tex`**: `Compositor::srv_cache` keeps only 1 shadow entry no matter
///   how many GOP frames are resident (zero hidden VRAM doubling).
pub(crate) struct Nv12GopCache {
    max_vram_bytes: usize,
    max_slots: usize,
    total_vram_bytes: usize,
    entries: HashMap<(u64, i64), CachedNv12Entry>,
    order: VecDeque<(u64, i64)>,
    present_tex: Option<(u32, u32, DXGI_FORMAT, ID3D11Texture2D)>,
    present_frame: *mut AVFrame,
}

// SAFETY: `Nv12GopCache` is owned exclusively by a single decode thread (`worker_loop` or
// `WebcamDecodeWorker`); `present_frame` is a plain heap-allocated FFmpeg `AVFrame` container
// freed on `Drop`.
unsafe impl Send for Nv12GopCache {}

impl Nv12GopCache {
    const SCREEN_MAX_VRAM_BYTES: usize = 192 * 1024 * 1024;
    const WEBCAM_MAX_VRAM_BYTES: usize = 64 * 1024 * 1024;
    const CLIP_MAX_VRAM_BYTES: usize = 128 * 1024 * 1024;
    const MAX_SLOTS: usize = 128;

    fn new(max_vram_bytes: usize, max_slots: usize) -> Self {
        let present_frame = unsafe { av_frame_alloc() };
        Self {
            max_vram_bytes: max_vram_bytes.max(16 * 1024 * 1024),
            max_slots: max_slots.clamp(8, 256),
            total_vram_bytes: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
            present_tex: None,
            present_frame,
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    fn contains(&self, stream_hash: u64, frame_bucket: i64) -> bool {
        self.entries.contains_key(&(stream_hash, frame_bucket))
    }

    /// Copy a decoded `AVFrame`'s D3D11 NV12/P010 texture slice GPU->GPU into the GOP ring.
    unsafe fn insert_from_avframe(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        frame: *const AVFrame,
        stream_hash: u64,
        frame_bucket: i64,
    ) -> bool {
        if frame.is_null() {
            return false;
        }
        let tex_ptr = (*frame).data[0] as *mut c_void;
        if tex_ptr.is_null() {
            return false;
        }
        let slice = (*frame).data[1] as u32;
        let Some(src_tex) = ID3D11Texture2D::from_raw_borrowed(&tex_ptr) else {
            return false;
        };
        let src_tex = src_tex.clone();
        self.insert_from_texture(
            device,
            ctx,
            &src_tex,
            slice,
            (*frame).width,
            (*frame).height,
            (*frame).color_range,
            stream_hash,
            frame_bucket,
        )
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn insert_from_texture(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        src_tex: &ID3D11Texture2D,
        src_slice: u32,
        visible_w: i32,
        visible_h: i32,
        color_range: AVColorRange::Type,
        stream_hash: u64,
        frame_bucket: i64,
    ) -> bool {
        if visible_w <= 0 || visible_h <= 0 {
            return false;
        }
        let mut sd = D3D11_TEXTURE2D_DESC::default();
        src_tex.GetDesc(&mut sd);
        if sd.Width < 2 || sd.Height < 2 {
            return false;
        }
        let vram_bytes = estimate_video_tex_bytes(sd.Width, sd.Height, sd.Format);
        let key = (stream_hash, frame_bucket);

        // Fast overwrite if this exact `(stream, bucket)` already exists with matching geometry.
        if let Some(existing) = self.entries.get_mut(&key) {
            if existing.tex_w == sd.Width
                && existing.tex_h == sd.Height
                && existing.format == sd.Format
            {
                ctx.CopySubresourceRegion(&existing.tex, 0, 0, 0, 0, src_tex, src_slice, None);
                existing.visible_w = visible_w;
                existing.visible_h = visible_h;
                existing.color_range = color_range;
                if let Some(pos) = self.order.iter().position(|k| *k == key) {
                    self.order.remove(pos);
                    self.order.push_back(key);
                }
                return true;
            }
            if let Some(removed) = self.entries.remove(&key) {
                self.total_vram_bytes = self.total_vram_bytes.saturating_sub(removed.vram_bytes);
            }
            if let Some(pos) = self.order.iter().position(|k| *k == key) {
                self.order.remove(pos);
            }
        }

        // Evict oldest LRU entries to stay within VRAM budget & slot cap, reusing a matching texture.
        let mut reused_tex: Option<ID3D11Texture2D> = None;
        while !self.entries.is_empty()
            && (self.entries.len() >= self.max_slots
                || self.total_vram_bytes.saturating_add(vram_bytes) > self.max_vram_bytes)
        {
            let Some(old_key) = self.order.pop_front() else {
                break;
            };
            if let Some(evicted) = self.entries.remove(&old_key) {
                self.total_vram_bytes = self.total_vram_bytes.saturating_sub(evicted.vram_bytes);
                if reused_tex.is_none()
                    && evicted.tex_w == sd.Width
                    && evicted.tex_h == sd.Height
                    && evicted.format == sd.Format
                {
                    reused_tex = Some(evicted.tex);
                }
            }
        }

        let dst_tex = match reused_tex {
            Some(t) => t,
            None => {
                let td = D3D11_TEXTURE2D_DESC {
                    Width: sd.Width,
                    Height: sd.Height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: sd.Format,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut t = None;
                if device.CreateTexture2D(&td, None, Some(&mut t)).is_err() {
                    return false;
                }
                let Some(t) = t else {
                    return false;
                };
                t
            }
        };

        ctx.CopySubresourceRegion(&dst_tex, 0, 0, 0, 0, src_tex, src_slice, None);
        self.total_vram_bytes = self.total_vram_bytes.saturating_add(vram_bytes);
        self.entries.insert(
            key,
            CachedNv12Entry {
                tex: dst_tex,
                tex_w: sd.Width,
                tex_h: sd.Height,
                format: sd.Format,
                visible_w,
                visible_h,
                color_range,
                vram_bytes,
            },
        );
        self.order.push_back(key);
        true
    }

    /// Retrieve a cached NV12/P010 frame as a compositor-ready `*const AVFrame` (`< 0.05 ms` GPU copy).
    /// Survives `scene_gen` changes because pre-composite raw decoded frames are scene-independent!
    unsafe fn get_as_avframe(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        stream_hash: u64,
        frame_bucket: i64,
    ) -> Option<*const AVFrame> {
        if self.present_frame.is_null() {
            return None;
        }
        let key = (stream_hash, frame_bucket);
        let (tex, tex_w, tex_h, fmt, vis_w, vis_h, color_range) = {
            let entry = self.entries.get(&key)?;
            (
                entry.tex.clone(),
                entry.tex_w,
                entry.tex_h,
                entry.format,
                entry.visible_w,
                entry.visible_h,
                entry.color_range,
            )
        };
        if let Some(pos) = self.order.iter().position(|k| *k == key) {
            self.order.remove(pos);
            self.order.push_back(key);
        }

        // Copy into our single reusable `present_tex` so `Compositor::srv_cache` stays at 1 entry.
        let need_present = self
            .present_tex
            .as_ref()
            .is_none_or(|(w, h, f, _)| *w != tex_w || *h != tex_h || *f != fmt);
        if need_present {
            let td = D3D11_TEXTURE2D_DESC {
                Width: tex_w,
                Height: tex_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: fmt,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut pt = None;
            device.CreateTexture2D(&td, None, Some(&mut pt)).ok()?;
            let pt = pt?;
            self.present_tex = Some((tex_w, tex_h, fmt, pt));
        }
        let (_, _, _, ref ptex) = self.present_tex.as_ref()?;
        ctx.CopyResource(ptex, &tex);

        (*self.present_frame).data[0] = ptex.as_raw() as *mut u8;
        (*self.present_frame).data[1] = std::ptr::null_mut();
        (*self.present_frame).width = vis_w;
        (*self.present_frame).height = vis_h;
        (*self.present_frame).color_range = color_range;
        Some(self.present_frame as *const AVFrame)
    }
}

impl Drop for Nv12GopCache {
    fn drop(&mut self) {
        if !self.present_frame.is_null() {
            unsafe {
                // `data[]` points to COM-owned `present_tex`, not FFmpeg `buf[]`.
                (*self.present_frame).data[0] = std::ptr::null_mut();
                (*self.present_frame).data[1] = std::ptr::null_mut();
                av_frame_free(&mut self.present_frame);
            }
        }
    }
}

/// Decode a frame from `dec`, populating `nv12_cache` with **every** intermediate frame swept
/// across the GOP on backward scrub misses so subsequent backward steps hit GPU VRAM in `< 1 ms`!
#[allow(clippy::too_many_arguments)]
unsafe fn decode_with_gop_sweep(
    dec: &mut Decoder,
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    nv12_cache: &mut Nv12GopCache,
    stream_hash: u64,
    target_sec: f64,
    approx_fps: f64,
    playing: bool,
    scrubbing: bool,
    fast_keyframe: bool,
    is_backward_step: bool,
) -> Result<(f64, *mut AVFrame)> {
    let fps = dec.fps().clamp(1.0, 240.0);
    let frame_dur = 1.0 / fps;
    let bucket_of = |t: f64| (t.max(0.0) * approx_fps).round() as i64;

    if playing && !scrubbing {
        let f = dec.advance_playback_to(target_sec)?;
        if !f.is_null() {
            let cur_t = dec.cur_time_sec();
            nv12_cache.insert_from_avframe(device, ctx, f, stream_hash, bucket_of(cur_t));
            let tb = bucket_of(target_sec);
            if tb != bucket_of(cur_t) && (target_sec - cur_t).abs() <= frame_dur * 0.75 {
                nv12_cache.insert_from_avframe(device, ctx, f, stream_hash, tb);
            }
        }
        return Ok((fps, f));
    }

    if fast_keyframe {
        let f = dec.seek_keyframe_fast(target_sec)?;
        if !f.is_null() {
            let cur_t = dec.cur_time_sec();
            nv12_cache.insert_from_avframe(device, ctx, f, stream_hash, bucket_of(cur_t));
        }
        return Ok((fps, f));
    }

    if is_backward_step {
        // Seek cleanly to the IDR preceding `target_sec`, bypassing `seek_keyframe_fast`'s
        // `<= 2*frame_dur` hold path so even 1-frame backward steps sweep & populate the GOP!
        let seek_hint = (target_sec - frame_dur * 2.5).max(0.0);
        let mut f = dec.seek_keyframe_fast(seek_hint)?;
        if f.is_null() {
            f = dec.seek_to_or_last(target_sec)?;
            if !f.is_null() {
                let cur_t = dec.cur_time_sec();
                nv12_cache.insert_from_avframe(device, ctx, f, stream_hash, bucket_of(cur_t));
            }
            return Ok((fps, f));
        }

        let mut cur_t = dec.cur_time_sec();
        if cur_t > target_sec + frame_dur * 0.5 {
            // Very near t=0 where `seek_keyframe_fast` held `cur_frame`: force exact backward seek.
            f = dec.seek_to_or_last(target_sec)?;
            if !f.is_null() {
                let exact_t = dec.cur_time_sec();
                nv12_cache.insert_from_avframe(device, ctx, f, stream_hash, bucket_of(exact_t));
                let tb = bucket_of(target_sec);
                if tb != bucket_of(exact_t) && (target_sec - exact_t).abs() <= frame_dur * 0.75 {
                    nv12_cache.insert_from_avframe(device, ctx, f, stream_hash, tb);
                }
            }
            return Ok((fps, f));
        }
        // For huge GOPs (>1.5s), skip straight to the 1.5s window immediately before `target_sec`
        // so we cache the frames the user is about to scrub back into without thrashing VRAM.
        if target_sec - cur_t > 1.5 {
            let skip_f = dec.seek_to_or_last((target_sec - 1.5).max(cur_t))?;
            if !skip_f.is_null() {
                f = skip_f;
                cur_t = dec.cur_time_sec();
            }
        }
        nv12_cache.insert_from_avframe(device, ctx, f, stream_hash, bucket_of(cur_t));

        // Sweep forward frame-by-frame up to `target_sec`, caching EVERY intermediate GOP frame!
        let mut steps = 0usize;
        while cur_t < target_sec - frame_dur * 0.45 && steps < 180 {
            let next_step = cur_t + frame_dur * 0.55;
            let next_f = dec.seek_to(next_step)?;
            if next_f.is_null() {
                break;
            }
            let next_t = dec.cur_time_sec();
            f = next_f;
            nv12_cache.insert_from_avframe(device, ctx, f, stream_hash, bucket_of(next_t));
            if next_t <= cur_t + 1e-6 {
                break;
            }
            cur_t = next_t;
            steps += 1;
        }

        if cur_t < target_sec - frame_dur * 0.6 {
            let exact_f = dec.seek_to_or_last(target_sec)?;
            if !exact_f.is_null() {
                f = exact_f;
                cur_t = dec.cur_time_sec();
                nv12_cache.insert_from_avframe(device, ctx, f, stream_hash, bucket_of(cur_t));
            }
        }
        let tb = bucket_of(target_sec);
        if !f.is_null() && tb != bucket_of(cur_t) && (target_sec - cur_t).abs() <= frame_dur * 0.75 {
            nv12_cache.insert_from_avframe(device, ctx, f, stream_hash, tb);
        }
        return Ok((fps, f));
    }

    // Exact forward scrub / settle refine / initial seek.
    let f = dec.seek_to_or_last(target_sec)?;
    if !f.is_null() {
        let cur_t = dec.cur_time_sec();
        nv12_cache.insert_from_avframe(device, ctx, f, stream_hash, bucket_of(cur_t));
        let tb = bucket_of(target_sec);
        if tb != bucket_of(cur_t) && (target_sec - cur_t).abs() <= frame_dur * 0.75 {
            nv12_cache.insert_from_avframe(device, ctx, f, stream_hash, tb);
        }
    }
    Ok((fps, f))
}

struct SharedNv12TransferSlot {
    cam_tex: ID3D11Texture2D,
    worker_tex: ID3D11Texture2D,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
}

impl SharedNv12TransferSlot {
    unsafe fn new(
        cam_dev: &ID3D11Device,
        worker_dev: &ID3D11Device,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
    ) -> Result<Self> {
        let mut td = D3D11_TEXTURE2D_DESC {
            Width: width.max(2),
            Height: height.max(2),
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0)
                as u32,
        };
        let mut cam_tex = None;
        if cam_dev.CreateTexture2D(&td, None, Some(&mut cam_tex)).is_err() {
            td.BindFlags = 0;
            cam_dev.CreateTexture2D(&td, None, Some(&mut cam_tex))?;
        }
        let cam_tex = cam_tex.ok_or_else(|| anyhow::anyhow!("cam transfer CreateTexture2D failed"))?;
        let dxgi_res: IDXGIResource1 = cam_tex.cast()?;
        let shared_handle = dxgi_res.CreateSharedHandle(
            None,
            DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0,
            PCWSTR::null(),
        )?;
        let worker_dev1: ID3D11Device1 = worker_dev.cast()?;
        let open_res: windows::core::Result<ID3D11Texture2D> =
            worker_dev1.OpenSharedResource1(shared_handle);
        let _ = CloseHandle(shared_handle);
        let worker_tex = open_res?;
        Ok(Self {
            cam_tex,
            worker_tex,
            width: td.Width,
            height: td.Height,
            format,
        })
    }
}

struct WebcamDecodeReq {
    cam_path: String,
    cam_hash: u64,
    target_sec: f64,
    approx_fps: f64,
    playing: bool,
    scrubbing: bool,
    fast_keyframe: bool,
    is_backward: bool,
}

/// Resolve preview screen decode target `(screen_decode_sec, screen_bucket)`.
/// Static freeze-hold clips (`clip.is_synth_speech()`) repeat a single frozen screen frame across
/// their entire duration (`freeze_*.mp4`). Pinning ONLY screen decode to `t = 0.0` (bucket `0`)
/// turns every scrub and refine tick into a `< 0.05 ms` L2 VRAM hit even on legacy 1-keyframe
/// freeze files, while keeping real `source_time_sec` for camera (`wt`), L1 `gop_cache`, cursor,
/// captions, and animations.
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

/// Compute independent `(screen_fast_keyframe, cam_fast_keyframe)` scrub flags.
/// Decoupling camera fast-keyframe from `screen_nv12_hit` keeps large jumps across the webcam
/// track fast even when the screen track hits bucket `0` on a static freeze-hold clip.
fn scrub_fast_keyframe_flags(
    is_static_screen_hold: bool,
    screen_nv12_hit: bool,
    cam_nv12_hit: Option<bool>,
    scrubbing: bool,
    is_refine_pass: bool,
    is_large_jump: bool,
) -> (bool, bool) {
    let eligible = scrubbing && !is_refine_pass && is_large_jump;
    let screen_fast = eligible && !is_static_screen_hold && !screen_nv12_hit;
    let cam_fast = eligible && cam_nv12_hit.is_some_and(|hit| !hit);
    (screen_fast, cam_fast)
}

/// Resolve `(store_bucket, learned_real_fps)` for a `WebcamDecodeResp` so `stream_fps_map`
/// updates to the camera stream's true FPS (e.g. 25 fps AI camera clips instead of the 30 fps
/// fallback) and L2 cache keys stay aligned on backward scrubs.
fn webcam_store_bucket(
    wt: f64,
    fallback_fps: f64,
    real_fps: f64,
    cam_fast_keyframe: bool,
    decoded_bucket: i64,
) -> (i64, Option<f64>) {
    let learned = (real_fps.is_finite() && (1.0..=240.0).contains(&real_fps)).then_some(real_fps);
    let effective_fps = learned.unwrap_or(fallback_fps);
    let store_bucket = if cam_fast_keyframe {
        decoded_bucket
    } else {
        (wt.max(0.0) * effective_fps).round() as i64
    };
    (store_bucket, learned)
}

struct WebcamDecodeResp {
    worker_tex: ID3D11Texture2D,
    visible_w: i32,
    visible_h: i32,
    color_range: AVColorRange::Type,
    fence_val: u64,
    decoded_bucket: i64,
    real_fps: f64,
}

/// Dedicated parallel webcam decode thread (`WIN-P0-2`) with its own `ID3D11Device` + NV12 GOP
/// cache + cross-device shared NT-handle NV12 transfer & `ID3D11Fence`, so webcam decode runs
/// concurrently with screen decode without `ID3D11VideoContext` serialization or stalling screen scrub!
struct WebcamDecodeWorker {
    tx: Option<std::sync::mpsc::SyncSender<WebcamDecodeReq>>,
    rx: std::sync::mpsc::Receiver<Option<WebcamDecodeResp>>,
    worker_wait_fence: ID3D11Fence,
    join: Option<JoinHandle<()>>,
}

impl WebcamDecodeWorker {
    fn spawn(worker_dev: ID3D11Device) -> Result<Self> {
        let cam_gpu = Gpu::create_backend(Backend::Hardware, false)?;
        let cam_ctx4: ID3D11DeviceContext4 = cam_gpu.context.cast()?;
        let (cam_fence, worker_wait_fence) =
            unsafe { create_shared_cross_device_fence(&cam_gpu.device, &worker_dev)? };
        // Probe shared NV12 texture support up front so unsupported drivers fall back cleanly.
        let _probe =
            unsafe { SharedNv12TransferSlot::new(&cam_gpu.device, &worker_dev, 64, 64, DXGI_FORMAT_NV12)? };

        let (tx, req_rx) = std::sync::mpsc::sync_channel::<WebcamDecodeReq>(1);
        let (resp_tx, rx) = std::sync::mpsc::sync_channel::<Option<WebcamDecodeResp>>(1);

        let join = std::thread::Builder::new()
            .name("openscreen-webcam-decoder".to_string())
            .spawn(move || {
                let mut pool = DecoderPool::new(3);
                let mut cam_nv12_cache = Nv12GopCache::new(
                    Nv12GopCache::WEBCAM_MAX_VRAM_BYTES,
                    Nv12GopCache::MAX_SLOTS,
                );
                let mut cam_fps_map: HashMap<u64, f64> = HashMap::new();
                let mut slots: [Option<SharedNv12TransferSlot>; 2] = [None, None];
                let mut next_slot: usize = 0;
                let mut fence_val: u64 = 0;

                while let Ok(req) = req_rx.recv() {
                    let known_fps = cam_fps_map
                        .get(&req.cam_hash)
                        .copied()
                        .unwrap_or(req.approx_fps);
                    let bucket = (req.target_sec.max(0.0) * known_fps).round() as i64;
                    let frame_ptr: Option<(*const AVFrame, i64, f64)> = unsafe {
                        if let Some(hit) = cam_nv12_cache.get_as_avframe(
                            &cam_gpu.device,
                            &cam_gpu.context,
                            req.cam_hash,
                            bucket,
                        ) {
                            Some((hit, bucket, known_fps))
                        } else if let Ok(wdec) = pool.get_or_open(&req.cam_path, &cam_gpu) {
                            let real_fps = wdec.fps().clamp(1.0, 240.0);
                            cam_fps_map.insert(req.cam_hash, real_fps);
                            match decode_with_gop_sweep(
                                wdec,
                                &cam_gpu.device,
                                &cam_gpu.context,
                                &mut cam_nv12_cache,
                                req.cam_hash,
                                req.target_sec,
                                real_fps,
                                req.playing,
                                req.scrubbing,
                                req.fast_keyframe,
                                req.is_backward,
                            ) {
                                Ok((rfps, f)) if !f.is_null() => {
                                    cam_fps_map.insert(req.cam_hash, rfps);
                                    let b = (wdec.cur_time_sec().max(0.0) * rfps).round() as i64;
                                    Some((f as *const AVFrame, b, rfps))
                                }
                                _ => None,
                            }
                        } else {
                            None
                        }
                    };

                    let resp = frame_ptr.and_then(|(fp, decoded_bucket, real_fps)| unsafe {
                        let tex_ptr = (*fp).data[0] as *mut c_void;
                        if tex_ptr.is_null() {
                            return None;
                        }
                        let src_slice = (*fp).data[1] as u32;
                        let src_tex = ID3D11Texture2D::from_raw_borrowed(&tex_ptr)?.clone();
                        let mut sd = D3D11_TEXTURE2D_DESC::default();
                        src_tex.GetDesc(&mut sd);

                        let sidx = next_slot % 2;
                        next_slot = next_slot.wrapping_add(1);
                        let need_new = slots[sidx].as_ref().is_none_or(|s| {
                            s.width != sd.Width || s.height != sd.Height || s.format != sd.Format
                        });
                        if need_new {
                            slots[sidx] = SharedNv12TransferSlot::new(
                                &cam_gpu.device,
                                &worker_dev,
                                sd.Width,
                                sd.Height,
                                sd.Format,
                            )
                            .ok();
                        }
                        let slot = slots[sidx].as_ref()?;
                        cam_gpu.context.CopySubresourceRegion(
                            &slot.cam_tex,
                            0,
                            0,
                            0,
                            0,
                            &src_tex,
                            src_slice,
                            None,
                        );
                        fence_val = fence_val.saturating_add(1);
                        if cam_ctx4.Signal(&cam_fence, fence_val).is_err() {
                            return None;
                        }
                        cam_gpu.context.Flush();
                        Some(WebcamDecodeResp {
                            worker_tex: slot.worker_tex.clone(),
                            visible_w: (*fp).width,
                            visible_h: (*fp).height,
                            color_range: (*fp).color_range,
                            fence_val,
                            decoded_bucket,
                            real_fps,
                        })
                    });

                    if resp_tx.send(resp).is_err() {
                        break;
                    }
                }
            })?;

        Ok(Self {
            tx: Some(tx),
            rx,
            worker_wait_fence,
            join: Some(join),
        })
    }

    fn dispatch(&self, req: WebcamDecodeReq) -> bool {
        self.tx.as_ref().is_some_and(|tx| tx.send(req).is_ok())
    }

    fn finish(&self, worker_ctx: &ID3D11DeviceContext) -> Option<WebcamDecodeResp> {
        let resp = self.rx.recv().ok()??;
        if let Ok(ctx4) = worker_ctx.cast::<ID3D11DeviceContext4>() {
            unsafe {
                let _ = ctx4.Wait(&self.worker_wait_fence, resp.fence_val);
            }
        }
        Some(resp)
    }
}

impl Drop for WebcamDecodeWorker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Bounded L1 GPU RGBA composited texture LRU cache for `< 0.15 ms` unchanged-scene hits.
struct GopGpuCache {
    width: u32,
    height: u32,
    scene_gen: u64,
    max_entries: usize,
    entries: HashMap<(u64, i64), ID3D11Texture2D>,
    order: VecDeque<(u64, i64)>,
}

impl GopGpuCache {
    const MAX_VRAM_BYTES: usize = 96 * 1024 * 1024;
    const MAX_SLOTS: usize = 64;

    fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            scene_gen: u64::MAX,
            max_entries: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn reset_if_needed(&mut self, width: u32, height: u32, scene_gen: u64) {
        if self.width == width && self.height == height && self.scene_gen == scene_gen {
            return;
        }
        self.entries.clear();
        self.order.clear();
        self.width = width;
        self.height = height;
        self.scene_gen = scene_gen;
        let bytes_per_tex = (width as usize).saturating_mul(height as usize).saturating_mul(4).max(1);
        self.max_entries = (Self::MAX_VRAM_BYTES / bytes_per_tex).clamp(4, Self::MAX_SLOTS);
    }

    fn get(&mut self, clip_hash: u64, frame_bucket: i64) -> Option<&ID3D11Texture2D> {
        let key = (clip_hash, frame_bucket);
        if self.entries.contains_key(&key) {
            if let Some(pos) = self.order.iter().position(|k| *k == key) {
                self.order.remove(pos);
                self.order.push_back(key);
            }
            self.entries.get(&key)
        } else {
            None
        }
    }

    fn insert_copy(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        src: &ID3D11Texture2D,
        clip_hash: u64,
        frame_bucket: i64,
    ) {
        if self.max_entries == 0 || self.width < 2 || self.height < 2 {
            return;
        }
        let key = (clip_hash, frame_bucket);
        if let Some(existing) = self.entries.get(&key) {
            unsafe {
                ctx.CopyResource(existing, src);
            }
            if let Some(pos) = self.order.iter().position(|k| *k == key) {
                self.order.remove(pos);
                self.order.push_back(key);
            }
            return;
        }
        // Reuse evicted texture if at capacity (zero GPU allocation churn!).
        let dst = if self.entries.len() >= self.max_entries {
            if let Some(old_key) = self.order.pop_front() {
                self.entries.remove(&old_key)
            } else {
                None
            }
        } else {
            None
        };
        let tex = match dst {
            Some(reused) => reused,
            None => {
                let td = D3D11_TEXTURE2D_DESC {
                    Width: self.width,
                    Height: self.height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut t = None;
                if unsafe { device.CreateTexture2D(&td, None, Some(&mut t)) }.is_err() {
                    return;
                }
                let Some(t) = t else {
                    return;
                };
                t
            }
        };
        unsafe {
            ctx.CopyResource(&tex, src);
        }
        self.entries.insert(key, tex);
        self.order.push_back(key);
    }
}

/// Multi-clip FFmpeg decoder pool (cap 3) so clip boundary crossings never re-open files (~190ms).
struct DecoderPool {
    cap: usize,
    entries: HashMap<String, Decoder>,
    order: VecDeque<String>,
}

impl DecoderPool {
    fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get_or_open(&mut self, path: &str, gpu: &Gpu) -> Result<&mut Decoder> {
        if !self.entries.contains_key(path) {
            if self.entries.len() >= self.cap {
                if let Some(old) = self.order.pop_front() {
                    self.entries.remove(&old);
                }
            }
            let dec = unsafe { Decoder::open(path, gpu)? };
            self.entries.insert(path.to_string(), dec);
            self.order.push_back(path.to_string());
        } else if let Some(pos) = self.order.iter().position(|p| p == path) {
            self.order.remove(pos);
            self.order.push_back(path.to_string());
        }
        Ok(self.entries.get_mut(path).expect("decoder present"))
    }
}

fn hash_str_u64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in s.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// Dedicated background zero-copy video decode & GPU composition worker.
///
/// The Win32 UI thread NEVER calls FFmpeg or blocks on video decode: it submits the latest
/// target timestamp to `mailbox`, reads `latest_srv()` in `< 0.001 ms`, blits the composed
/// GPU texture into `layout.viewport`, and paints cached Direct2D chrome + playhead at 60–144 Hz!
pub struct AsyncVideoWorker {
    mailbox: Arc<LatestTargetMailbox>,
    slots: Arc<Mutex<[Option<OutputSlot>; 3]>>,
    published_slot: Arc<AtomicUsize>,
    published_gen: Arc<AtomicU64>,
    clip_slots: Arc<Mutex<[Option<OutputSlot>; 3]>>,
    clip_published_slot: Arc<AtomicUsize>,
    clip_published_gen: Arc<AtomicU64>,
    fence_bridge: Arc<CrossDeviceFenceBridge>,
    ready_event: SendHandle,
    join: Option<JoinHandle<()>>,
}

impl AsyncVideoWorker {
    /// Spawn the background zero-copy video worker on its **own dedicated `ID3D11Device`**.
    /// Only `ui_device` (free-threaded resource creation) is passed to open NT shared SRVs;
    /// the UI thread's immediate `ID3D11DeviceContext` / Direct2D state is NEVER touched!
    pub fn spawn(
        ui_device: ID3D11Device,
        used_warp_fallback: bool,
        initial_w: u32,
        initial_h: u32,
        telemetry: PerfTelemetry,
    ) -> Result<Self> {
        let _ = ensure_onnx_runtime_env();
        let ev = unsafe { CreateEventW(None, false, false, None)? };
        let ready_event = SendHandle(ev.0 as isize);
        let mailbox = Arc::new(LatestTargetMailbox::new());
        let slots: Arc<Mutex<[Option<OutputSlot>; 3]>> = Arc::new(Mutex::new([None, None, None]));
        let published_slot = Arc::new(AtomicUsize::new(usize::MAX));
        let published_gen = Arc::new(AtomicU64::new(0));
        let clip_slots: Arc<Mutex<[Option<OutputSlot>; 3]>> =
            Arc::new(Mutex::new([None, None, None]));
        let clip_published_slot = Arc::new(AtomicUsize::new(usize::MAX));
        let clip_published_gen = Arc::new(AtomicU64::new(0));
        let fence_bridge = Arc::new(CrossDeviceFenceBridge::new());

        let m_worker = Arc::clone(&mailbox);
        let s_worker = Arc::clone(&slots);
        let p_slot = Arc::clone(&published_slot);
        let p_gen = Arc::clone(&published_gen);
        let cs_worker = Arc::clone(&clip_slots);
        let cp_slot = Arc::clone(&clip_published_slot);
        let cp_gen = Arc::clone(&clip_published_gen);
        let f_worker = Arc::clone(&fence_bridge);

        let join = std::thread::Builder::new()
            .name("openscreen-video-worker".to_string())
            .spawn(move || {
                Self::worker_loop(
                    ui_device,
                    used_warp_fallback,
                    initial_w,
                    initial_h,
                    m_worker,
                    s_worker,
                    p_slot,
                    p_gen,
                    cs_worker,
                    cp_slot,
                    cp_gen,
                    f_worker,
                    ready_event,
                    telemetry,
                );
            })?;

        Ok(Self {
            mailbox,
            slots,
            published_slot,
            published_gen,
            clip_slots,
            clip_published_slot,
            clip_published_gen,
            fence_bridge,
            ready_event,
            join: Some(join),
        })
    }

    pub fn ready_event_handle(&self) -> HANDLE {
        self.ready_event.as_handle()
    }

    pub fn submit(&self, req: VideoWorkerRequest) -> u64 {
        self.mailbox.submit(req)
    }

    /// Pause or resume background decode & composition (used during export, `EXP-P0-1`).
    pub fn set_paused(&self, paused: bool) {
        self.mailbox.set_paused(paused);
    }

    pub fn is_paused(&self) -> bool {
        self.mailbox.is_paused()
    }

    /// Close the videos the preview keeps open: Windows refuses to delete an open file.
    pub fn release_media(&self) {
        self.mailbox.release_media();
    }

    pub fn published_generation(&self) -> u64 {
        self.published_gen
            .load(Ordering::Acquire)
            .wrapping_add(self.clip_published_gen.load(Ordering::Acquire))
    }

    /// Lock-free / sub-microsecond retrieval of the latest published zero-copy UI-device SRV.
    pub fn latest_srv(&self) -> Option<(ID3D11ShaderResourceView, u32, u32)> {
        let (srv, w, h, _, _) = self.latest_srv_with_sync()?;
        Some((srv, w, h))
    }

    /// Retrieve the latest published zero-copy UI-device SRV along with `(slot_idx, fence_val)`
    /// for GPU-side `ID3D11DeviceContext4::Wait` synchronization (`WIN-P0-1`).
    pub fn latest_srv_with_sync(
        &self,
    ) -> Option<(ID3D11ShaderResourceView, u32, u32, usize, u64)> {
        let idx = self.published_slot.load(Ordering::Acquire);
        if idx >= 3 {
            return None;
        }
        let fence_val = self.fence_bridge.slot_fence_value(idx, false);
        let guard = self.slots.lock().ok()?;
        let slot = guard[idx].as_ref()?;
        Some((slot.ui_srv.clone(), slot.width, slot.height, idx, fence_val))
    }

    /// Lock-free retrieval of the latest zero-copy UI-device `ID3D11Texture2D` for `EditClip`.
    pub fn latest_clip_tex(&self) -> Option<(ID3D11Texture2D, u32, u32)> {
        let (tex, w, h, _, _) = self.latest_clip_tex_with_sync()?;
        Some((tex, w, h))
    }

    /// Retrieve the latest `EditClip` shared `ID3D11Texture2D` along with `(slot_idx, fence_val)`.
    pub fn latest_clip_tex_with_sync(&self) -> Option<(ID3D11Texture2D, u32, u32, usize, u64)> {
        let idx = self.clip_published_slot.load(Ordering::Acquire);
        if idx >= 3 {
            return None;
        }
        let fence_val = self.fence_bridge.slot_fence_value(idx, true);
        let guard = self.clip_slots.lock().ok()?;
        let slot = guard[idx].as_ref()?;
        Some((slot.ui_tex.clone(), slot.width, slot.height, idx, fence_val))
    }

    /// Queue a cross-device GPU-side `Wait` on the UI `ID3D11DeviceContext` before sampling `fence_val`.
    pub fn wait_ui_gpu(&self, ui_ctx: &ID3D11DeviceContext, fence_val: u64) {
        self.fence_bridge.wait_ui_gpu(ui_ctx, fence_val);
    }

    /// Signal on the UI `ID3D11DeviceContext` after sampling finishes so the worker GPU may reuse slots.
    pub fn signal_ui_read_complete(
        &self,
        ui_ctx: &ID3D11DeviceContext,
        main_slot: Option<usize>,
        clip_slot: Option<usize>,
    ) {
        self.fence_bridge
            .signal_ui_read_complete(ui_ctx, main_slot, clip_slot);
    }

    /// Clear published slot (used when project resets to empty workspace).
    pub fn clear_published(&self) {
        self.published_slot.store(usize::MAX, Ordering::Release);
        self.clip_published_slot.store(usize::MAX, Ordering::Release);
    }

    pub fn clear_clip_published(&self) {
        self.clip_published_slot.store(usize::MAX, Ordering::Release);
    }

    #[allow(clippy::too_many_arguments)]
    fn worker_loop(
        ui_device: ID3D11Device,
        used_warp_fallback: bool,
        initial_w: u32,
        initial_h: u32,
        mailbox: Arc<LatestTargetMailbox>,
        slots: Arc<Mutex<[Option<OutputSlot>; 3]>>,
        published_slot: Arc<AtomicUsize>,
        published_gen: Arc<AtomicU64>,
        clip_slots: Arc<Mutex<[Option<OutputSlot>; 3]>>,
        clip_published_slot: Arc<AtomicUsize>,
        clip_published_gen: Arc<AtomicU64>,
        fence_bridge: Arc<CrossDeviceFenceBridge>,
        ready_event: SendHandle,
        telemetry: PerfTelemetry,
    ) {
        let want_backend = if used_warp_fallback {
            Backend::Cpu
        } else {
            Backend::Hardware
        };
        let gpu = match Gpu::create_backend(want_backend, false)
            .or_else(|_| Gpu::create_backend(Backend::Cpu, false))
        {
            Ok(g) => g,
            Err(err) => {
                eprintln!("[video-worker] dedicated Gpu::create_backend failed: {err:#}");
                return;
            }
        };
        let worker_dev = gpu.device.clone();
        let worker_ctx = gpu.context.clone();
        let mut gpu_sync = match WorkerGpuSync::new(&worker_dev, &worker_ctx, &ui_device, &fence_bridge) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("[video-worker] WorkerGpuSync init failed: {err:#}");
                return;
            }
        };

        let (mut cur_w, mut cur_h) = Compositor::normalize_render_size(initial_w, initial_h);
        let mut compositor = match Compositor::new_sized(&gpu, cur_w, cur_h) {
            Ok(c) => {
                let wake_mb = Arc::clone(&mailbox);
                c.set_segmentation_mask_ready_callback(Some(Arc::new(move || {
                    wake_mb.wake_for_recompose();
                })));
                Some(c)
            }
            Err(err) => {
                eprintln!("[video-worker] Compositor::new_sized failed: {err:#}");
                return;
            }
        };
        let mut clip_compositor: Option<Compositor> = None;
        let mut clip_comp_dims: (u32, u32) = (0, 0);
        let mut clip_scene_key: Option<(String, u16, u32, u32)> = None;
        let mut clip_gop_cache = GopGpuCache::new();
        let mut clip_nv12_cache = Nv12GopCache::new(
            Nv12GopCache::CLIP_MAX_VRAM_BYTES,
            Nv12GopCache::MAX_SLOTS,
        );
        let mut clip_last_src_sec: f64 = -10.0;
        let mut clip_last_path: String = String::new();
        let mut cfg = Cfg::c8();
        let mut full_mblur_n: u32 = 1;
        let mut screen_pool = DecoderPool::new(5);
        let mut webcam_pool = DecoderPool::new(3);
        let mut webcam_worker: Option<WebcamDecodeWorker> = None;
        let mut webcam_worker_failed = gpu.backend == Backend::Cpu;
        let mut screen_nv12_cache = Nv12GopCache::new(
            Nv12GopCache::SCREEN_MAX_VRAM_BYTES,
            Nv12GopCache::MAX_SLOTS,
        );
        let mut webcam_nv12_cache = Nv12GopCache::new(
            Nv12GopCache::WEBCAM_MAX_VRAM_BYTES,
            Nv12GopCache::MAX_SLOTS,
        );
        let mut stream_fps_map: HashMap<u64, f64> = HashMap::new();
        let mut cursor_state = PreviewCursorState::default();
        let mut gop_cache = GopGpuCache::new();
        let mut current_doc: Option<Arc<AxcutDocument>> = None;
        let mut full_scene: Option<Scene> = None;
        let mut synced_clip_idx: Option<usize> = None;
        let mut synced_clip_turned: bool = false;
        let mut synced_scene_gen: u64 = u64::MAX;
        let mut last_gen: u64 = 0;
        let mut last_decoded_source_sec: f64 = -10.0;
        let mut last_decoded_clip: String = String::new();
        let mut pending_refine: Option<VideoWorkerRequest> = None;
        let mut playback_cache_skip: u64 = 0;

        loop {
            // 16 ms settle refine (down from 45 ms) so fast scrub sharpens on the next 60 Hz frame.
            let timeout = pending_refine.as_ref().map(|_| Duration::from_millis(16));
            let next_item = mailbox.wait_for_next(last_gen, timeout);
            if mailbox.is_stopped() {
                break;
            }
            for released in mailbox.take_releases() {
                screen_pool = DecoderPool::new(5);
                webcam_pool = DecoderPool::new(3);
                webcam_worker = None;
                let _ = released.send(());
            }

            let (req, is_refine_pass) = match next_item {
                Some((gen_now, req, doc_upd)) => {
                    last_gen = gen_now;
                    if let Some(d) = doc_upd {
                        current_doc = Some(d);
                    }
                    pending_refine = None;
                    (req, false)
                }
                None => {
                    if let Some(refine_req) = pending_refine.take() {
                        (refine_req, true)
                    } else {
                        continue;
                    }
                }
            };

            // Dedicated zero-copy D3D11VA preview path for `ActiveDialog::EditClip` (`#201`):
            // freezes main-stage composition behind the dimmed backdrop so EditClip gets 100% of
            // hardware decode & GPU bandwidth across multi-clip projects!
            if let Some(ref cp) = req.clip_preview {
                let t0 = Instant::now();
                let screen_file = resolve_scene_asset_path(&cp.video_path);
                if !Path::new(&screen_file).is_file() {
                    clip_published_slot.store(usize::MAX, Ordering::Release);
                    continue;
                }
                let (cw, ch) = Compositor::normalize_render_size(cp.pv_w.max(64), cp.pv_h.max(64));
                if clip_compositor.is_none() || clip_comp_dims != (cw, ch) {
                    let built = match clip_compositor.take() {
                        Some(old) => old.resized(cw, ch),
                        None => Compositor::new_sized(&gpu, cw, ch),
                    };
                    match built {
                        Ok(c) => {
                            clip_compositor = Some(c);
                            clip_comp_dims = (cw, ch);
                            clip_scene_key = None;
                        }
                        Err(err) => {
                            eprintln!("[video-worker] clip compositor init failed: {err:#}");
                            continue;
                        }
                    }
                }
                let Some(ccomp) = clip_compositor.as_ref() else {
                    continue;
                };
                let want_key = (screen_file.clone(), cp.rotation_deg, cw, ch);
                if clip_scene_key.as_ref() != Some(&want_key) {
                    let raw_json = serde_json::json!({
                        "clips": [{
                            "screenPath": screen_file,
                            "webcamPath": "",
                            "sourceStartSec": 0.0,
                            "sourceEndSec": 86400.0,
                            "webcamOffsetSec": 0.0,
                            "hasAudio": false
                        }],
                        "layout": {
                            "preset": "no-webcam",
                            "webcamSize": 1.0,
                            "webcamShape": "square",
                            "webcamMirror": false,
                            "webcamPosition": null,
                            "webcamReactiveZoom": false
                        },
                        "effects": {
                            "padding": 0.0,
                            "blur": false,
                            "shadow": 0.0,
                            "roundnessFrac": 0.0,
                            "motionBlur": 0.0
                        },
                        "background": { "kind": "color", "color": "#070a0f" },
                        "zoomRegions": [],
                        "speedRegions": [],
                        "cursor": {
                            "show": false,
                            "size": 1.0,
                            "smoothing": 0.0,
                            "motionBlur": 0.0,
                            "clickBounce": 0.0,
                            "clipToBounds": false,
                            "theme": "default"
                        },
                        "cropByClip": [null],
                        "rotationByClip": [cp.rotation_deg],
                        "output": { "width": cw, "height": ch, "fps": 60.0 }
                    });
                    if let Ok(sc) = Scene::from_json(&raw_json.to_string()) {
                        let mut lp = live_params_from_scene(&sc);
                        lp.has_webcam = false;
                        ccomp.set_live_params(lp);
                        ccomp.set_scene(Some(sc));
                        ccomp.clear_cursor();
                        clip_scene_key = Some(want_key);
                    }
                }

                let pub_idx = clip_published_slot.load(Ordering::Acquire);
                let write_idx = if pub_idx < 3 { (pub_idx + 1) % 3 } else { 0 };
                let write_slot_ok = if let Ok(mut sg) = clip_slots.lock() {
                    let needs_alloc = sg[write_idx]
                        .as_ref()
                        .is_none_or(|s| s.width != cw || s.height != ch);
                    if needs_alloc {
                        match OutputSlot::new_shared(&worker_dev, &ui_device, cw, ch) {
                            Ok(slot) => {
                                sg[write_idx] = Some(slot);
                                true
                            }
                            Err(err) => {
                                eprintln!("[video-worker] clip OutputSlot failed: {err:#}");
                                false
                            }
                        }
                    } else {
                        true
                    }
                } else {
                    false
                };
                if !write_slot_ok {
                    continue;
                }
                let (cslot_tex, cslot_rtv) = {
                    let Ok(sg) = clip_slots.lock() else { continue };
                    let Some(s) = sg[write_idx].as_ref() else { continue };
                    (s.worker_tex.clone(), s.worker_rtv.clone())
                };
                unsafe {
                    gpu_sync.wait_before_slot_write(&fence_bridge, write_idx, true);
                }

                let stream_hash = hash_str_u64(&screen_file);
                let clip_hash = stream_hash
                    ^ ((cp.rotation_deg as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
                let clip_fps = stream_fps_map.get(&stream_hash).copied().unwrap_or(60.0);
                let frame_bucket = (cp.source_time_sec.max(0.0) * clip_fps).round() as i64;
                clip_gop_cache.reset_if_needed(cw, ch, cp.rotation_deg as u64);

                if let Some(cached_tex) = clip_gop_cache.get(clip_hash, frame_bucket) {
                    unsafe {
                        worker_ctx.CopyResource(&cslot_tex, cached_tex);
                        gpu_sync.finish_slot_write(&worker_ctx, &fence_bridge, write_idx, true);
                    }
                    clip_published_slot.store(write_idx, Ordering::Release);
                    clip_published_gen.fetch_add(1, Ordering::Release);
                    unsafe {
                        let _ = SetEvent(ready_event.as_handle());
                    }
                    telemetry.record_video_decode(
                        t0.elapsed().as_secs_f64() * 1000.0,
                        true,
                        false,
                        None,
                    );
                    clip_last_src_sec = cp.source_time_sec;
                    clip_last_path = screen_file;
                    continue;
                }

                let clip_nv12_hit = clip_nv12_cache.contains(stream_hash, frame_bucket);
                let fast_keyframe = !clip_nv12_hit
                    && req.scrubbing
                    && !is_refine_pass
                    && (clip_last_path != screen_file
                        || (cp.source_time_sec - clip_last_src_sec).abs() > 0.35);
                let is_backward = !req.playing
                    && clip_last_path == screen_file
                    && cp.source_time_sec < clip_last_src_sec - 1e-4;

                let (fps, sf, is_hw, nv12_cached_hit): (f64, *const AVFrame, Option<bool>, bool) =
                    if clip_nv12_hit {
                        if let Some(cached_av) = unsafe {
                            clip_nv12_cache.get_as_avframe(
                                &worker_dev,
                                &worker_ctx,
                                stream_hash,
                                frame_bucket,
                            )
                        } {
                            (clip_fps, cached_av, None, true)
                        } else {
                            continue;
                        }
                    } else {
                        match screen_pool.get_or_open(&screen_file, &gpu) {
                            Ok(sdec) => unsafe {
                                let hw = Some(sdec.is_hardware_d3d11va());
                                match decode_with_gop_sweep(
                                    sdec,
                                    &worker_dev,
                                    &worker_ctx,
                                    &mut clip_nv12_cache,
                                    stream_hash,
                                    cp.source_time_sec,
                                    clip_fps,
                                    req.playing,
                                    req.scrubbing,
                                    fast_keyframe,
                                    is_backward,
                                ) {
                                    Ok((real_fps, frame)) => {
                                        stream_fps_map.insert(stream_hash, real_fps);
                                        (real_fps, frame as *const AVFrame, hw, false)
                                    }
                                    Err(_) => continue,
                                }
                            },
                            Err(_) => continue,
                        }
                    };
                if sf.is_null() {
                    continue;
                }

                let mut clip_cfg = Cfg::c8();
                clip_cfg.cursor = false;
                clip_cfg.bg_blur = 0.0;
                clip_cfg.mblur_n = 1;
                ccomp.set_timeline_time(Some(cp.source_time_sec as f32));
                ccomp.set_programme_time(Some(cp.source_time_sec as f32));
                ccomp.set_cursor_time(Some(cp.source_time_sec as f32));
                ccomp.set_has_webcam(false);
                let frame_idx = (cp.source_time_sec.max(0.0) * fps.max(1.0)).round() as f32;
                let composed_ok = unsafe { ccomp.compose_frame(sf, sf, frame_idx, &clip_cfg).is_ok() };
                if !composed_ok {
                    continue;
                }
                unsafe {
                    ccomp.blit_to(&cslot_rtv, 0.0, 0.0, cw as f32, ch as f32);
                    gpu_sync.finish_slot_write(&worker_ctx, &fence_bridge, write_idx, true);
                }
                if !fast_keyframe {
                    clip_gop_cache.insert_copy(
                        &worker_dev,
                        &worker_ctx,
                        &cslot_tex,
                        clip_hash,
                        frame_bucket,
                    );
                }
                clip_published_slot.store(write_idx, Ordering::Release);
                clip_published_gen.fetch_add(1, Ordering::Release);
                unsafe {
                    let _ = SetEvent(ready_event.as_handle());
                }
                clip_last_src_sec = cp.source_time_sec;
                clip_last_path = screen_file;
                if fast_keyframe {
                    pending_refine = Some(req);
                }
                telemetry.record_video_decode(
                    t0.elapsed().as_secs_f64() * 1000.0,
                    nv12_cached_hit,
                    fast_keyframe,
                    is_hw,
                );
                continue;
            }

            let Some(ref doc) = current_doc else {
                continue;
            };
            if doc.timeline.clips.is_empty() {
                published_slot.store(usize::MAX, Ordering::Release);
                continue;
            }

            let t0 = Instant::now();
            let (norm_w, norm_h) = Compositor::normalize_render_size(req.vp_w, req.vp_h);
            if norm_w != cur_w || norm_h != cur_h {
                if let Some(comp) = compositor.take() {
                    match comp.resized(norm_w, norm_h) {
                        Ok(resized) => {
                            compositor = Some(resized);
                            cur_w = norm_w;
                            cur_h = norm_h;
                            synced_scene_gen = u64::MAX;
                        }
                        Err(err) => {
                            eprintln!("[video-worker] resize failed: {err:#}");
                            break;
                        }
                    }
                }
            }

            let Some(comp) = compositor.as_ref() else {
                break;
            };

            if synced_scene_gen != req.scene_gen {
                match build_preview_scene_and_cfg(doc, cur_w, cur_h, 60.0) {
                    Ok((scene, next_cfg, next_mblur_n)) => {
                        let lp = live_params_from_scene(&scene);
                        cfg = next_cfg;
                        full_mblur_n = next_mblur_n;
                        comp.set_live_params(lp);
                        full_scene = Some(scene);
                        synced_clip_idx = None;
                        synced_clip_turned = false;
                        synced_scene_gen = req.scene_gen;
                    }
                    Err(err) => {
                        eprintln!("[video-worker] Scene sync failed: {err:#}");
                    }
                }
            }

            // Pick next non-published triple-buffer write slot so UI thread never races on SRV.
            let pub_idx = published_slot.load(Ordering::Acquire);
            let write_idx = if pub_idx < 3 { (pub_idx + 1) % 3 } else { 0 };

            // Ensure cross-device shared output slot matches `(cur_w, cur_h)`.
            let write_slot_ok = if let Ok(mut sg) = slots.lock() {
                let needs_alloc = sg[write_idx]
                    .as_ref()
                    .is_none_or(|s| s.width != cur_w || s.height != cur_h);
                if needs_alloc {
                    match OutputSlot::new_shared(&worker_dev, &ui_device, cur_w, cur_h) {
                        Ok(slot) => {
                            sg[write_idx] = Some(slot);
                            true
                        }
                        Err(err) => {
                            eprintln!("[video-worker] OutputSlot::new_shared failed: {err:#}");
                            false
                        }
                    }
                } else {
                    true
                }
            } else {
                false
            };
            if !write_slot_ok {
                continue;
            }
            let (slot_tex, slot_rtv) = {
                let Ok(sg) = slots.lock() else { continue };
                let Some(s) = sg[write_idx].as_ref() else { continue };
                (s.worker_tex.clone(), s.worker_rtv.clone())
            };
            unsafe {
                gpu_sync.wait_before_slot_write(&fence_bridge, write_idx, false);
            }

            let visible = resolve_visible_clips(doc);
            let pos = resolve_native_position(req.timeline_sec, &visible, &doc.timeline.clips);
            let (clip, source_time_sec) = match pos.as_ref() {
                Some(p) => (p.clip.clone(), p.source_time_sec),
                None => match doc.timeline.clips.first() {
                    Some(c) => (c.clone(), c.source_start_sec),
                    None => continue,
                },
            };
            let (active_clip_idx, win_s0, win_s1) =
                scene_clip_window_from_position(pos.as_ref(), &clip);
            if synced_clip_idx != Some(active_clip_idx) {
                if let Some(ref full) = full_scene {
                    let clip_scene = full.for_clip_window(active_clip_idx, win_s0, win_s1);
                    synced_clip_turned = clip_scene.screen_turned();
                    comp.set_scene(Some(clip_scene));
                    synced_clip_idx = Some(active_clip_idx);
                }
            }
            let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) else {
                continue;
            };
            let screen_file = resolve_scene_asset_path(&asset.original_path);
            if !Path::new(&screen_file).is_file() {
                // A new voice waits for its still picture, which is the image on screen.
                if clip.inserted_speech.is_none() {
                    published_slot.store(usize::MAX, Ordering::Release);
                }
                continue;
            }

            let screen_hash = hash_str_u64(&screen_file);
            let clip_hash = screen_hash
                ^ ((active_clip_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let approx_fps = stream_fps_map
                .get(&screen_hash)
                .copied()
                .or_else(|| {
                    asset
                        .video
                        .as_ref()
                        .map(|v| v.fps)
                        .filter(|f| *f >= 1.0 && *f <= 240.0)
                })
                .unwrap_or(60.0);
            // Clamp before looking up either cache or dispatching the webcam.
            let source_time_sec = camera_preview_last_frame(asset, &clip, approx_fps)
                .map_or(source_time_sec, |last| source_time_sec.min(last));
            let frame_bucket = (source_time_sec.max(0.0) * approx_fps).round() as i64;
            gop_cache.reset_if_needed(cur_w, cur_h, req.scene_gen);

            // L1 fast GPU composited cache hit (`< 0.15 ms`, zero FFmpeg decode, zero CPU spin!).
            // Never return a stale-mask cached frame while a webcam segmentation effect is active
            // without a fresh mask (prevents stale silhouettes & allows first-click paused update!).
            let shader_fx_just_landed = comp.shader_fx_landed();
            let scene_has_webcam_effect = full_scene
                .as_ref()
                .and_then(|s| s.webcam_effect.as_ref())
                .is_some_and(|e| matches!(e.mode.as_str(), "transparent" | "blur" | "custom"));
            let allow_gop_hit = !shader_fx_just_landed
                && req.anim_override_sec.is_none()
                && (!scene_has_webcam_effect || (comp.has_webcam_mask() && comp.segmentation_mask_fresh()));
            if allow_gop_hit {
                if let Some(cached_tex) = gop_cache.get(clip_hash, frame_bucket) {
                    unsafe {
                        worker_ctx.CopyResource(&slot_tex, cached_tex);
                        gpu_sync.finish_slot_write(&worker_ctx, &fence_bridge, write_idx, false);
                    }
                    published_slot.store(write_idx, Ordering::Release);
                    published_gen.fetch_add(1, Ordering::Release);
                    unsafe {
                        let _ = SetEvent(ready_event.as_handle());
                    }
                    telemetry.record_video_decode(
                        t0.elapsed().as_secs_f64() * 1000.0,
                        true,
                        false,
                        None,
                    );
                    last_decoded_source_sec = source_time_sec;
                    last_decoded_clip = screen_file;
                    continue;
                }
            }

            cursor_state.sync_for_clip(
                comp,
                &screen_file,
                full_scene.as_ref(),
                active_clip_idx,
                synced_clip_turned,
            );

            let is_static_screen_hold = clip.is_synth_speech();
            let (screen_decode_sec, screen_bucket) =
                preview_screen_decode_target(&clip, source_time_sec, approx_fps);
            let is_large_jump = last_decoded_clip != screen_file
                || (source_time_sec - last_decoded_source_sec).abs() > 0.35;
            let is_backward_step = !req.playing
                && last_decoded_clip == screen_file
                && source_time_sec < last_decoded_source_sec - 1e-4;
            let screen_nv12_hit = screen_nv12_cache.contains(screen_hash, screen_bucket);

            let camera = openscreen_core::scene::clip_camera(asset, &clip);
            let cam_file = camera
                .map(|c| resolve_scene_asset_path(c.path))
                .filter(|p| webcam_is_real(p, &screen_file) && Path::new(p).is_file());
            let cam_info = cam_file.as_ref().map(|cam_path| {
                let offset_sec = camera.map_or(0.0, |c| c.offset_ms as f64 / 1000.0);
                let wt = (source_time_sec - offset_sec).max(0.0);
                let cam_hash = hash_str_u64(cam_path);
                let cam_fps = stream_fps_map.get(&cam_hash).copied().unwrap_or(30.0);
                let cam_bucket = (wt * cam_fps).round() as i64;
                let cam_nv12_hit = webcam_nv12_cache.contains(cam_hash, cam_bucket);
                (
                    cam_path.clone(),
                    cam_hash,
                    wt,
                    cam_fps,
                    cam_bucket,
                    cam_nv12_hit,
                )
            });

            let (screen_fast_keyframe, cam_fast_keyframe) = scrub_fast_keyframe_flags(
                is_static_screen_hold,
                screen_nv12_hit,
                cam_info.as_ref().map(|c| c.5),
                req.scrubbing,
                is_refine_pass,
                is_large_jump,
            );
            let screen_is_backward = !is_static_screen_hold && is_backward_step;

            // WIN-P0-2: Dispatch webcam decode onto its dedicated thread BEFORE screen decode so
            // dual-stream decode latency is `max(screen, cam)` instead of `screen + cam`!
            let mut cam_dispatched = false;
            if let Some((ref cam_path, cam_hash, wt, cam_fps, _, cam_nv12_hit)) = cam_info {
                if !cam_nv12_hit {
                    if webcam_worker.is_none() && !webcam_worker_failed {
                        match WebcamDecodeWorker::spawn(worker_dev.clone()) {
                            Ok(w) => webcam_worker = Some(w),
                            Err(_) => webcam_worker_failed = true,
                        }
                    }
                    if let Some(ref ww) = webcam_worker {
                        cam_dispatched = ww.dispatch(WebcamDecodeReq {
                            cam_path: cam_path.clone(),
                            cam_hash,
                            target_sec: wt,
                            approx_fps: cam_fps,
                            playing: req.playing,
                            scrubbing: req.scrubbing,
                            fast_keyframe: cam_fast_keyframe,
                            is_backward: is_backward_step,
                        });
                    }
                }
            }

            // Resolve screen frame: L2 pre-composite NV12 GOP ring hit (`< 0.1 ms`, survives `scene_gen`!)
            // or D3D11VA / software decode with full backward GOP sweep caching.
            let (fps, sf, is_hw, decoded_from_nv12_cache): (
                f64,
                *const AVFrame,
                Option<bool>,
                bool,
            ) = if screen_nv12_hit {
                if let Some(cached_av) = unsafe {
                    screen_nv12_cache.get_as_avframe(
                        &worker_dev,
                        &worker_ctx,
                        screen_hash,
                        screen_bucket,
                    )
                } {
                    (approx_fps, cached_av, None, true)
                } else {
                    continue;
                }
            } else {
                let Ok(sdec) = screen_pool.get_or_open(&screen_file, &gpu) else {
                    if cam_dispatched {
                        if let Some(ref ww) = webcam_worker {
                            let _ = ww.finish(&worker_ctx);
                        }
                    }
                    continue;
                };
                let hw = Some(sdec.is_hardware_d3d11va());
                match unsafe {
                    decode_with_gop_sweep(
                        sdec,
                        &worker_dev,
                        &worker_ctx,
                        &mut screen_nv12_cache,
                        screen_hash,
                        screen_decode_sec,
                        approx_fps,
                        req.playing,
                        req.scrubbing,
                        screen_fast_keyframe,
                        screen_is_backward,
                    )
                } {
                    Ok((real_fps, f)) => {
                        stream_fps_map.insert(screen_hash, real_fps);
                        if is_static_screen_hold
                            && !f.is_null()
                            && !screen_nv12_cache.contains(screen_hash, 0)
                        {
                            unsafe {
                                screen_nv12_cache.insert_from_avframe(
                                    &worker_dev,
                                    &worker_ctx,
                                    f,
                                    screen_hash,
                                    0,
                                );
                            }
                        }
                        (real_fps, f as *const AVFrame, hw, false)
                    }
                    Err(_) => {
                        if cam_dispatched {
                            if let Some(ref ww) = webcam_worker {
                                let _ = ww.finish(&worker_ctx);
                            }
                        }
                        continue;
                    }
                }
            };
            if sf.is_null() {
                if cam_dispatched {
                    if let Some(ref ww) = webcam_worker {
                        let _ = ww.finish(&worker_ctx);
                    }
                }
                continue;
            }

            // Collect webcam frame (from L2 cache, parallel worker completion, or same-device fallback).
            let (has_cam, wf): (bool, *const AVFrame) =
                if let Some((ref cam_path, cam_hash, wt, cam_fps, cam_bucket, _)) = cam_info {
                    if cam_dispatched {
                        let resp = webcam_worker
                            .as_ref()
                            .and_then(|ww| ww.finish(&worker_ctx));
                        if let Some(r) = resp {
                            let (store_bucket, learned_fps) = webcam_store_bucket(
                                wt,
                                cam_fps,
                                r.real_fps,
                                cam_fast_keyframe,
                                r.decoded_bucket,
                            );
                            if let Some(rfps) = learned_fps {
                                stream_fps_map.insert(cam_hash, rfps);
                            }
                            unsafe {
                                webcam_nv12_cache.insert_from_texture(
                                    &worker_dev,
                                    &worker_ctx,
                                    &r.worker_tex,
                                    0,
                                    r.visible_w,
                                    r.visible_h,
                                    r.color_range,
                                    cam_hash,
                                    store_bucket,
                                );
                                match webcam_nv12_cache.get_as_avframe(
                                    &worker_dev,
                                    &worker_ctx,
                                    cam_hash,
                                    store_bucket,
                                ) {
                                    Some(wf_ptr) => (true, wf_ptr),
                                    None => (true, sf),
                                }
                            }
                        } else {
                            (true, sf)
                        }
                    } else if let Some(cached_cam) = unsafe {
                        webcam_nv12_cache.get_as_avframe(
                            &worker_dev,
                            &worker_ctx,
                            cam_hash,
                            cam_bucket,
                        )
                    } {
                        (true, cached_cam)
                    } else if let Ok(wdec) = webcam_pool.get_or_open(cam_path, &gpu) {
                        match unsafe {
                            decode_with_gop_sweep(
                                wdec,
                                &worker_dev,
                                &worker_ctx,
                                &mut webcam_nv12_cache,
                                cam_hash,
                                wt,
                                cam_fps,
                                req.playing,
                                req.scrubbing,
                                cam_fast_keyframe,
                                is_backward_step,
                            )
                        } {
                            Ok((real_cfps, f)) if !f.is_null() => {
                                stream_fps_map.insert(cam_hash, real_cfps);
                                (true, f as *const AVFrame)
                            }
                            _ => (true, sf),
                        }
                    } else {
                        (false, sf)
                    }
                } else {
                    (false, sf)
                };

            let programme_t = req
                .anim_override_sec
                .unwrap_or_else(|| project_doc_raw_to_programme_sec(doc, req.timeline_sec));
            comp.set_timeline_time(Some(source_time_sec as f32));
            comp.set_programme_time(Some(programme_t as f32));
            comp.set_cursor_time(Some(source_time_sec as f32));
            comp.set_has_webcam(has_cam);
            comp.set_segmentation_scrubbing(req.scrubbing && !is_refine_pass);

            // Force `mblur_n = 1` during scrubbing (8× faster compose during live drag!).
            cfg.mblur_n = if req.scrubbing && !is_refine_pass {
                1
            } else {
                full_mblur_n
            };
            let frame_idx = (source_time_sec * fps.max(1.0)).round().max(0.0) as f32;
            let composed_ok = unsafe { comp.compose_frame(sf, wf, frame_idx, &cfg).is_ok() };
            if !composed_ok {
                continue;
            }

            unsafe {
                comp.blit_to(&slot_rtv, 0.0, 0.0, cur_w as f32, cur_h as f32);
                gpu_sync.finish_slot_write(&worker_ctx, &fence_bridge, write_idx, false);
            }

            let any_fast_keyframe = screen_fast_keyframe || cam_fast_keyframe;
            // Cache exact composited frames into L1 GPU cache on the worker's own device
            // (skip fast-keyframe approx, stale/pending segmentation masks, and throttle playback writes).
            let allow_gop_insert = !any_fast_keyframe
                && req.anim_override_sec.is_none()
                && (!scene_has_webcam_effect
                    || (comp.has_webcam_mask()
                        && comp.segmentation_mask_fresh()
                        && (!req.scrubbing || is_refine_pass)));
            if allow_gop_insert {
                let should_cache = if req.playing && !req.scrubbing {
                    playback_cache_skip = playback_cache_skip.wrapping_add(1);
                    playback_cache_skip.is_multiple_of(2)
                } else {
                    true
                };
                if should_cache {
                    let exact_bucket = (source_time_sec.max(0.0) * approx_fps).round() as i64;
                    gop_cache.insert_copy(&worker_dev, &worker_ctx, &slot_tex, clip_hash, exact_bucket);
                }
            }
            // During active webcam cutout scrubbing, schedule a 16 ms crisp refine pass once scrub settles
            // even on intra/keyframe hits so the final resting frame gets a fresh ONNX silhouette!
            let need_seg_refine =
                scene_has_webcam_effect && has_cam && req.scrubbing && !is_refine_pass;

            published_slot.store(write_idx, Ordering::Release);
            published_gen.fetch_add(1, Ordering::Release);
            unsafe {
                let _ = SetEvent(ready_event.as_handle());
            }

            last_decoded_source_sec = source_time_sec;
            last_decoded_clip = screen_file;
            if any_fast_keyframe || need_seg_refine {
                pending_refine = Some(req);
            }

            telemetry.record_video_decode(
                t0.elapsed().as_secs_f64() * 1000.0,
                decoded_from_nv12_cache,
                any_fast_keyframe,
                is_hw,
            );
        }
    }
}

impl Drop for AsyncVideoWorker {
    fn drop(&mut self) {
        self.mailbox.stop();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        unsafe {
            let _ = CloseHandle(self.ready_event.as_handle());
        }
    }
}

pub use crate::native_export::{
    export_project_native_cancellable, export_project_video, export_project_video_cancellable,
    new_export_control, NativeExportOutcome, NativeExportRequest,
};

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutClip, AxcutZoomRegion, RegionOrigin,
        ZoomFocus,
    };
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT,
    };
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    fn sample_bridge_doc() -> AxcutDocument {
        let mut doc = create_empty_document("win_bridge", "Bridge Smoke", "2026-12-12T00:00:00Z");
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
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.zoom_ranges.push(AxcutZoomRegion {
            id: "z1".into(),
            start_ms: 200.0,
            end_ms: 2000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(0.2),
            source_end_sec: Some(2.0),
            depth: 2,
            focus: ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: None,
            rotation_preset: None,
            custom_scale: None,
            source: None,
            hide_cursor: None,
        });
        doc
    }

    #[test]
    fn compositor_live_session_plays_seeks_resizes_and_presents_zero_copy() {
        let mut device = None;
        let mut context = None;
        let mut used_warp = false;
        let levels = [D3D_FEATURE_LEVEL_11_0];
        let hw = unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        if hw.is_err() || device.is_none() {
            used_warp = true;
            unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            }
            .expect("WARP D3D11 device");
        }
        let device = device.expect("device");
        let context = context.expect("context");

        let mut session = CompositorLiveSession::new(device.clone(), context, used_warp, 960, 540)
            .expect("CompositorLiveSession::new");
        let doc = sample_bridge_doc();
        session.resize(1280, 720).expect("resize");
        assert_eq!(session.render_size(), (1280, 720));

        session.sync_document(&doc, 60.0).expect("sync_document");
        session.seek(&doc, 0.5);
        assert!((session.timeline_sec() - 0.5).abs() < 1e-6);

        session.play();
        assert!(session.is_playing());

        let td = D3D11_TEXTURE2D_DESC {
            Width: 1280,
            Height: 720,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe { device.CreateTexture2D(&td, None, Some(&mut tex)) }.expect("CreateTexture2D");
        let tex = tex.expect("texture");
        let mut rtv = None;
        unsafe { device.CreateRenderTargetView(&tex, None, Some(&mut rtv)) }.expect("CreateRTV");
        let rtv = rtv.expect("rtv");

        let vp = ViewportRect {
            x: 100.0,
            y: 60.0,
            width: 800.0,
            height: 450.0,
            scale: 1.0,
        };
        let (outcome, audio_plan) = session
            .present_to_rtv(&doc, 0.25, vp, rtv, None)
            .expect("present_to_rtv");
        assert!(outcome.zero_copy);
        assert_eq!(outcome.presented_width, 1280);
        assert_eq!(outcome.presented_height, 720);
        assert!((audio_plan.timeline_sec - 0.75).abs() < 1e-5);

        session.pause();
        assert!(!session.is_playing());
    }

    #[test]
    fn scene_with_webcam_effect_and_crop_roundtrips_into_compositor_scene() {
        let mut doc = sample_bridge_doc();
        doc.legacy_editor = Some(serde_json::json!({
            "webcamLayoutPreset": "picture-in-picture",
            "webcamMirrored": true,
            "webcamReactiveZoom": true,
            "webcamMaskShape": "square",
            "webcamRoundness": 0.9,
            "webcamAnchor": "bottom-left",
            "webcamBackgroundMode": "transparent",
            "webcamBlurIntensity": 0.6,
            "webcamCropRegion": { "x": 0.125, "y": 0.125, "width": 0.5, "height": 0.5 }
        }));

        let mut desc = build_scene_description(
            &doc,
            SceneOutput {
                width: 1280,
                height: 720,
                fps: Some(60.0),
            },
        );
        resolve_scene_assets_in_place(&mut desc);
        let fx = desc.webcam_effect.as_ref().expect("webcam_effect present");
        assert_eq!(fx.mode, "transparent");
        assert!(
            fx.model_path.as_deref().is_some_and(|p| {
                p.ends_with("pp_humansegv2_lite_320x192.onnx")
                    || p.ends_with("selfie_segmentation_landscape.onnx")
            }),
            "expected resolved selfie segmentation onnx path, got {:?}",
            fx.model_path
        );

        let json = serde_json::to_string(&desc).expect("serialize scene");
        let parsed = Scene::from_json(&json).expect("compositor Scene::from_json");
        assert_eq!(parsed.layout.preset, "picture-in-picture");
        assert!(parsed.layout.webcam_mirror);
        let crop = parsed.layout.webcam_crop.expect("parsed webcam_crop");
        assert!((crop.width - 0.5).abs() < 1e-5);
        assert_eq!(parsed.effects.webcam_shadow, Some(0.0));
        assert_eq!(
            parsed.webcam_effect.as_ref().map(|e| e.mode.as_str()),
            Some("transparent")
        );
    }

    #[test]
    fn onnx_selfie_segmentation_runs_when_runtime_available() {
        let ort = ensure_onnx_runtime_env();
        let model = resolve_selfie_segmentation_model()
            .expect("selfie_segmentation_landscape.onnx should exist in public/mediapipe");
        let Some(ort_path) = ort else {
            eprintln!("skipping ONNX inference test: onnxruntime.dll not found on host");
            return;
        };
        assert!(ort_path.is_file());
        let mut seg = openscreen_compositor::segmentation::Segmenter::load(&model)
            .expect("Segmenter::load with ORT_DYLIB_PATH");
        let w = seg.input_width() as usize;
        let h = seg.input_height() as usize;
        // Synthetic portrait frame (bright center oval on dark background)
        let mut rgb = vec![16_u8; w * h * 3];
        for y in (h / 4)..(h * 3 / 4) {
            for x in (w / 3)..(w * 2 / 3) {
                let i = (y * w + x) * 3;
                rgb[i] = 220;
                rgb[i + 1] = 185;
                rgb[i + 2] = 165;
            }
        }
        let mask = seg.run(&rgb).expect("Segmenter::run");
        assert_eq!(mask.len(), w * h);
        eprintln!(
            "ONNX selfie segmentation succeeded ({}x{}, {} bytes mask via {})",
            w,
            h,
            mask.len(),
            ort_path.display()
        );
    }

    #[test]
    fn latest_target_mailbox_coalesces_rapid_scrubs_and_nonblocking_worker_runs() {
        let mailbox = Arc::new(LatestTargetMailbox::new());
        let doc = Arc::new(sample_bridge_doc());
        let decodes = Arc::new(AtomicUsize::new(0));
        let final_seen = Arc::new(Mutex::new(0.0_f64));

        let m_bg = Arc::clone(&mailbox);
        let d_bg = Arc::clone(&decodes);
        let f_bg = Arc::clone(&final_seen);
        let worker = std::thread::spawn(move || {
            let mut last_gen = 0;
            while let Some((g, req, _)) = m_bg.wait_for_next(last_gen, None) {
                last_gen = g;
                d_bg.fetch_add(1, Ordering::SeqCst);
                if let Ok(mut f) = f_bg.lock() {
                    *f = req.timeline_sec;
                }
                // Simulate a 25ms FFmpeg decode pass while UI blasts 100 scrub updates!
                std::thread::sleep(Duration::from_millis(25));
            }
        });

        // Push 100 rapid scrub targets (~1ms total) — UI thread never blocks!
        let submit_start = Instant::now();
        for i in 1..=100 {
            mailbox.submit(VideoWorkerRequest {
                timeline_sec: (i as f64) * 0.05,
                anim_override_sec: None,
                playing: false,
                scrubbing: true,
                vp_w: 960,
                vp_h: 540,
                scene_gen: 1,
                doc_update: if i == 1 { Some(Arc::clone(&doc)) } else { None },
                clip_preview: None,
            });
        }
        let submit_ms = submit_start.elapsed().as_secs_f64() * 1000.0;
        assert!(submit_ms < 20.0, "100 scrub submits must be non-blocking (got {submit_ms:.2}ms)");

        // Wait briefly for worker to process the final coalesced target
        std::thread::sleep(Duration::from_millis(80));
        mailbox.stop();
        let _ = worker.join();

        let count = decodes.load(Ordering::SeqCst);
        let landed = *final_seen.lock().unwrap();
        assert!(
            count <= 3,
            "100 rapid scrub targets must coalesce into <=3 decodes (got {count})"
        );
        assert!(
            (landed - 5.0).abs() < 1e-6,
            "coalescing worker must land on exact final target 5.0s (got {landed})"
        );
    }

    #[test]
    fn pipeline_windows_forward_scrub_within_same_frame_bucket_does_zero_reseeks() {
        // Test against a real recorded MP4 if available on this Windows host (e.g. Round 8 captures).
        let candidate = Path::new(r"C:\Users\etien\Videos\OpenScreen\recording-1797155758463.mp4");
        if !candidate.is_file() {
            return;
        }
        let gpu = Gpu::create_backend(Backend::Hardware, false)
            .or_else(|_| Gpu::create_backend(Backend::Cpu, false))
            .expect("Gpu::create_backend");
        let mut dec = unsafe { Decoder::open(candidate.to_str().unwrap(), &gpu) }.expect("open MP4");

        // Initial seek to t = 1.002s (lands on 1.0167s at 60fps).
        let f0 = unsafe { dec.seek_to_or_last(1.002) }.expect("seek 1.002");
        assert!(!f0.is_null());
        let seeks_after_init = dec.keyframe_seek_count();

        // Slow forward scrub pixels INSIDE the same 16.7ms frame bucket -> MUST do ZERO keyframe reseeks!
        for t in [1.004, 1.006, 1.009, 1.012, 1.015, 1.018] {
            let f = unsafe { dec.seek_to_or_last(t) }.expect("slow forward scrub");
            assert!(!f.is_null());
        }
        assert_eq!(
            dec.keyframe_seek_count(),
            seeks_after_init,
            "slow forward scrub inside a single 16.7ms frame bucket must perform 0 keyframe reseeks"
        );

        // Sequential playback across 0.5s -> MUST do ZERO keyframe reseeks!
        for step in 1..=30 {
            let t = 1.018 + (step as f64) * (1.0 / 60.0);
            let f = unsafe { dec.advance_playback_to(t) }.expect("advance_playback_to");
            assert!(!f.is_null());
        }
        assert_eq!(
            dec.keyframe_seek_count(),
            seeks_after_init,
            "forward playback across 30 frames must perform 0 keyframe reseeks"
        );

        // Audio-tail seek past video EOF (19.10s on 18.80s video) -> holds last frame cleanly!
        let f_eof = unsafe { dec.seek_to_or_last(19.10) }.expect("seek past video EOF");
        assert!(!f_eof.is_null(), "seeking into [18.80..19.20s] tail must hold last video frame");
        let seeks_after_eof = dec.keyframe_seek_count();
        let f_eof2 = unsafe { dec.seek_to_or_last(19.15) }.expect("second seek past video EOF");
        assert!(!f_eof2.is_null());
        assert_eq!(
            dec.keyframe_seek_count(),
            seeks_after_eof,
            "repeated seeks inside EOF tail must hit known_eof_pts clamp with 0 extra reseeks"
        );
    }

    #[test]
    fn async_video_worker_dedicated_device_preserves_d2d_ui_and_renders_initial_frame_and_wallpaper()
    {
        let project_path =
            Path::new(r"C:\Users\etien\Videos\OpenScreen\recording-1797155758463.openscreen");
        if !project_path.is_file() {
            return;
        }
        let raw = std::fs::read_to_string(project_path).expect("read .openscreen fixture");
        let doc: AxcutDocument = serde_json::from_str(&raw).expect("parse .openscreen fixture");
        let mut state =
            crate::ui_model::EditorPilotState::new(doc, crate::theme::ThemeMode::Dark, "en");
        let gpu = crate::win_gpu::ZeroCopyGpuPipeline::new().expect("ZeroCopyGpuPipeline::new");

        let w: u32 = 1280;
        let h: u32 = 800;
        let dpi: f32 = 96.0;
        let init_layout = crate::ui_model::compute_editor_layout(&state, w as f32, h as f32);

        // 1. Prime initial t = 0.0s frame immediately (as Win32PilotSession::create does).
        gpu.submit_async_video_target(&state, &init_layout, 1.0, true);
        let deadline = Instant::now() + Duration::from_secs(5);
        while gpu.async_video_published_gen() < 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            gpu.async_video_published_gen() >= 1,
            "AsyncVideoWorker must publish initial t=0.0s cross-device shared texture"
        );

        let region_stats = |bgra: &[u8], x0: u32, y0: u32, rw: u32, rh: u32| -> (f64, f64, f64, f64) {
            let mut sum_luma = 0.0_f64;
            let mut sum_r = 0.0_f64;
            let mut sum_g = 0.0_f64;
            let mut sum_b = 0.0_f64;
            let mut count = 0_u64;
            let xe = (x0 + rw).min(w);
            let ye = (y0 + rh).min(h);
            for y in y0.min(h)..ye {
                for x in x0.min(w)..xe {
                    let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
                    let b = bgra[idx] as f64;
                    let g = bgra[idx + 1] as f64;
                    let r = bgra[idx + 2] as f64;
                    sum_luma += 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    sum_r += r;
                    sum_g += g;
                    sum_b += b;
                    count += 1;
                }
            }
            let n = count.max(1) as f64;
            (sum_luma / n, sum_r / n, sum_g / n, sum_b / n)
        };
        let region_variance = |bgra: &[u8], x0: u32, y0: u32, rw: u32, rh: u32| -> f64 {
            let (mean, _, _, _) = region_stats(bgra, x0, y0, rw, rh);
            let mut acc = 0.0_f64;
            let mut count = 0_u64;
            let xe = (x0 + rw).min(w);
            let ye = (y0 + rh).min(h);
            for y in y0.min(h)..ye {
                for x in x0.min(w)..xe {
                    let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
                    let luma = 0.2126 * (bgra[idx + 2] as f64)
                        + 0.7152 * (bgra[idx + 1] as f64)
                        + 0.0722 * (bgra[idx] as f64);
                    let d = luma - mean;
                    acc += d * d;
                    count += 1;
                }
            }
            (acc / (count.max(1) as f64)).sqrt()
        };

        // Render t = 0.0s live async video + Direct2D UI.
        let (frame0, lay0) = gpu
            .render_to_bgra_pixels_with_mode(w, h, dpi, &state, true)
            .expect("render Frame 0 with async video");
        let vp_x = lay0.viewport.x.round() as u32;
        let vp_y = lay0.viewport.y.round() as u32;
        let vp_w = lay0.viewport.width.round() as u32;
        let vp_h = lay0.viewport.height.round() as u32;

        // Verify padding: 50 margin renders real wallpaper11.jpg (NOT pure black!).
        let (pad_luma0, pad_r0, pad_g0, pad_b0) =
            region_stats(&frame0, vp_x + 16, vp_y + 16, 48, 48);
        assert!(
            pad_luma0 > 15.0,
            "t=0.0s stage padding margin must render wallpaper11.jpg, not pure black (luma={pad_luma0:.2}, rgb=({pad_r0:.1},{pad_g0:.1},{pad_b0:.1}))"
        );
        // Verify stage center renders real t=0.0s screen recording (NOT pure black!).
        let (mid_luma0, _, _, _) =
            region_stats(&frame0, vp_x + vp_w / 2 - 40, vp_y + vp_h / 2 - 40, 80, 80);
        assert!(
            mid_luma0 > 10.0,
            "t=0.0s stage center must render real video frame, not black (luma={mid_luma0:.2})"
        );

        // 2. Hammer concurrent worker decodes + UI D2D renders across 20 playback & scrub steps!
        let mut last_gen = gpu.async_video_published_gen();
        for (i, &t_sec) in [
            0.4, 0.8, 1.2, 2.0, 3.0, 4.5, 6.0, 7.5, 9.0, 10.5, 12.0, 13.7, 11.0, 8.5, 5.2, 2.8,
            1.5, 6.4, 9.8, 13.7,
        ]
        .iter()
        .enumerate()
        {
            state.timeline_sec = t_sec;
            state.playing = i < 10;
            state.active_drag = if i >= 10 {
                Some(crate::ui_model::ActiveDrag::TimelineScrub)
            } else {
                None
            };
            let _ = gpu
                .render_to_bgra_pixels_with_mode(w, h, dpi, &state, true)
                .expect("concurrent UI D2D + PSBlit render must never fail");
            std::thread::sleep(Duration::from_millis(12));
        }
        state.playing = false;
        state.active_drag = None;
        state.timeline_sec = 13.7;
        gpu.submit_async_video_target(&state, &lay0, 1.0, false);
        let settle_deadline = Instant::now() + Duration::from_secs(3);
        while gpu.async_video_published_gen() <= last_gen && Instant::now() < settle_deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        last_gen = gpu.async_video_published_gen();
        assert!(last_gen >= 2, "worker must advance published generations during playback/scrub");

        let (frame_final, lay_final) = gpu
            .render_to_bgra_pixels_with_mode(w, h, dpi, &state, true)
            .expect("final render after 20 concurrent async frames");

        // 3. Verify P0 regression is 100% gone: Direct2D UI chrome MUST remain vivid & intact!
        let topbar_std = region_variance(&frame_final, 0, 0, w, 42);
        let inspector_std = region_variance(
            &frame_final,
            lay_final.inspector.x.round() as u32,
            lay_final.inspector.y.round() as u32,
            lay_final.inspector.width.round() as u32,
            lay_final.inspector.height.round() as u32,
        );
        let export_r = lay_final.export_btn;
        let (_, exp_r, exp_g, exp_b) = region_stats(
            &frame_final,
            export_r.x.round() as u32 + 4,
            export_r.y.round() as u32 + 4,
            (export_r.width.round() as u32).saturating_sub(8).max(4),
            (export_r.height.round() as u32).saturating_sub(8).max(4),
        );
        let (pad_luma_f, _, _, _) = region_stats(&frame_final, vp_x + 16, vp_y + 16, 48, 48);
        let (mid_luma_f, _, _, _) =
            region_stats(&frame_final, vp_x + vp_w / 2 - 40, vp_y + vp_h / 2 - 40, 80, 80);

        assert!(
            topbar_std > 12.0,
            "TopBar Direct2D UI must remain intact after concurrent playback/scrub (std={topbar_std:.2})"
        );
        assert!(
            inspector_std > 10.0,
            "Inspector Direct2D UI must remain intact after concurrent playback/scrub (std={inspector_std:.2})"
        );
        assert!(
            exp_g > exp_r + 25.0 && exp_g > 100.0,
            "Export button brand green must remain rendered by D2D (rgb=({exp_r:.1},{exp_g:.1},{exp_b:.1}))"
        );
        assert!(
            pad_luma_f > 15.0,
            "Post-scrub stage padding must still render wallpaper11.jpg (luma={pad_luma_f:.2})"
        );
        assert!(
            mid_luma_f > 10.0,
            "Post-scrub stage center must still render live video (luma={mid_luma_f:.2})"
        );
        eprintln!(
            "[R9.5 GPU pixel regression PASS] gen={last_gen} pad_luma=({pad_luma0:.1}->{pad_luma_f:.1}) mid_luma=({mid_luma0:.1}->{mid_luma_f:.1}) topbar_std={topbar_std:.1} insp_std={inspector_std:.1} export_rgb=({exp_r:.0},{exp_g:.0},{exp_b:.0})"
        );
    }

    #[test]
    fn round14a_mailbox_wake_for_recompose_and_clip_preview_routing() {
        let mailbox = Arc::new(LatestTargetMailbox::new());
        let woken = Arc::new(AtomicUsize::new(0));
        let last_was_clip = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mb_bg = Arc::clone(&mailbox);
        let w_bg = Arc::clone(&woken);
        let c_bg = Arc::clone(&last_was_clip);

        let worker = std::thread::spawn(move || {
            let mut seen = 0u64;
            while let Some((gen, req, _doc)) = mb_bg.wait_for_next(seen, None) {
                seen = gen;
                c_bg.store(req.clip_preview.is_some(), Ordering::SeqCst);
                w_bg.fetch_add(1, Ordering::SeqCst);
            }
        });

        // 1. Normal frame submit
        mailbox.submit(VideoWorkerRequest {
            timeline_sec: 1.5,
            anim_override_sec: None,
            playing: false,
            scrubbing: false,
            vp_w: 960,
            vp_h: 540,
            scene_gen: 1,
            doc_update: None,
            clip_preview: None,
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while woken.load(Ordering::SeqCst) < 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(woken.load(Ordering::SeqCst), 1);

        // 2. Paused ONNX mask-ready callback fires `wake_for_recompose()` with NO new submit!
        mailbox.wake_for_recompose();
        let deadline = Instant::now() + Duration::from_secs(2);
        while woken.load(Ordering::SeqCst) < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            woken.load(Ordering::SeqCst) >= 2,
            "wake_for_recompose must immediately wake parked worker to recompose with fresh mask"
        );

        // 3. EditClip modal preview routes through `clip_preview` on the same async mailbox
        mailbox.submit(VideoWorkerRequest {
            timeline_sec: 1.5,
            anim_override_sec: None,
            playing: false,
            scrubbing: true,
            vp_w: 960,
            vp_h: 540,
            scene_gen: 1,
            doc_update: None,
            clip_preview: Some(ClipPreviewRequest {
                video_path: "dummy.mp4".to_string(),
                source_time_sec: 2.25,
                rotation_deg: 90,
                pv_w: 640,
                pv_h: 360,
            }),
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while woken.load(Ordering::SeqCst) < 3 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(last_was_clip.load(Ordering::SeqCst));

        mailbox.stop();
        let _ = worker.join();
    }

    fn create_test_d3d11_device() -> (ID3D11Device, ID3D11DeviceContext, bool) {
        let mut device = None;
        let mut context = None;
        let mut used_warp = false;
        let levels = [D3D_FEATURE_LEVEL_11_0];
        let hw = unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        if hw.is_err() || device.is_none() {
            used_warp = true;
            unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            }
            .expect("WARP D3D11 device");
        }
        (device.expect("device"), context.expect("context"), used_warp)
    }

    #[test]
    fn win_p0_1_cross_device_d3d11_fence_synchronizes_without_cpu_busy_spin() {
        let (worker_dev, worker_ctx, used_warp) = create_test_d3d11_device();
        let (ui_dev, ui_ctx, _) = create_test_d3d11_device();
        let bridge = CrossDeviceFenceBridge::new();
        let mut sync =
            WorkerGpuSync::new(&worker_dev, &worker_ctx, &ui_dev, &bridge).expect("WorkerGpuSync");

        if !used_warp {
            assert!(
                bridge.is_gpu_fence_active(),
                "modern Windows D3D11 hardware must activate ID3D11Fence GPU-side sync (zero CPU spin)"
            );
        }

        unsafe {
            sync.wait_before_slot_write(&bridge, 0, false);
            sync.finish_slot_write(&worker_ctx, &bridge, 0, false);
        }
        if bridge.is_gpu_fence_active() {
            let val = bridge.slot_fence_value(0, false);
            assert_eq!(val, 1, "worker fence must advance to 1 on first slot write");
            bridge.wait_ui_gpu(&ui_ctx, val);
            bridge.signal_ui_read_complete(&ui_ctx, Some(0), None);
            assert!(
                bridge.slot_ui_read_fence[0].load(Ordering::Acquire) >= 1,
                "UI completion fence must advance after sampling slot 0"
            );
            unsafe {
                sync.wait_before_slot_write(&bridge, 0, false);
                sync.finish_slot_write(&worker_ctx, &bridge, 0, false);
            }
            assert_eq!(bridge.slot_fence_value(0, false), 2);
        }
    }

    #[test]
    fn win_p0_2_nv12_gop_cache_survives_scene_gen_and_hits_backward_scrub_frames() {
        let (dev, ctx, _) = create_test_d3d11_device();
        let mut nv12_cache = Nv12GopCache::new(64 * 1024 * 1024, 64);

        let td = D3D11_TEXTURE2D_DESC {
            Width: 320,
            Height: 180,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut src_tex = None;
        unsafe { dev.CreateTexture2D(&td, None, Some(&mut src_tex)) }.expect("NV12 src texture");
        let src_tex = src_tex.expect("NV12 src texture");

        let stream_hash = hash_str_u64("demo_screen.mp4");
        // Populate 30 consecutive GOP frames (simulating a backward GOP sweep).
        for bucket in 0..30_i64 {
            let ok = unsafe {
                nv12_cache.insert_from_texture(
                    &dev,
                    &ctx,
                    &src_tex,
                    0,
                    320,
                    180,
                    AVColorRange::AVCOL_RANGE_MPEG,
                    stream_hash,
                    bucket,
                )
            };
            assert!(ok, "NV12 GOP insert must succeed for bucket {bucket}");
        }
        assert_eq!(nv12_cache.len(), 30);

        // Simulate backward scrub across ALL 30 buckets while changing `scene_gen` every step!
        // L1 BGRA cache resets on `scene_gen`, while L2 `Nv12GopCache` MUST keep 100% hit rate!
        let mut bgra_l1 = GopGpuCache::new();
        let mut first_present_ptr: Option<*mut u8> = None;
        for (step, bucket) in (0..30_i64).rev().enumerate() {
            bgra_l1.reset_if_needed(640, 360, (step as u64) + 1);
            assert!(
                bgra_l1.get(stream_hash, bucket).is_none(),
                "L1 BGRA cache clears on scene_gen change"
            );
            let hit = unsafe { nv12_cache.get_as_avframe(&dev, &ctx, stream_hash, bucket) };
            let frame_ptr = hit.expect("L2 Nv12GopCache MUST hit across scene_gen changes!");
            unsafe {
                assert!(!(*frame_ptr).data[0].is_null());
                assert_eq!((*frame_ptr).width, 320);
                assert_eq!((*frame_ptr).height, 180);
                match first_present_ptr {
                    None => first_present_ptr = Some((*frame_ptr).data[0]),
                    Some(p) => assert_eq!(
                        (*frame_ptr).data[0], p,
                        "Nv12GopCache must reuse a single present_tex so Compositor::srv_cache stays 1 entry"
                    ),
                }
            }
        }

        // Verify LRU eviction cap (8 slots, insert 12 -> oldest 4 evicted, newest 8 retained).
        let mut small = Nv12GopCache::new(64 * 1024 * 1024, 8);
        for bucket in 0..12_i64 {
            assert!(unsafe {
                small.insert_from_texture(
                    &dev,
                    &ctx,
                    &src_tex,
                    0,
                    320,
                    180,
                    AVColorRange::AVCOL_RANGE_MPEG,
                    stream_hash,
                    bucket,
                )
            });
        }
        assert_eq!(small.len(), 8);
        assert!(!small.contains(stream_hash, 0));
        assert!(!small.contains(stream_hash, 3));
        assert!(small.contains(stream_hash, 4));
        assert!(small.contains(stream_hash, 11));
    }

    #[test]
    fn exp_p0_1_mailbox_pause_parks_worker_during_export_and_resumes_cleanly() {
        let mailbox = Arc::new(LatestTargetMailbox::new());
        let processed = Arc::new(AtomicUsize::new(0));
        let last_sec = Arc::new(Mutex::new(0.0_f64));

        let mb_bg = Arc::clone(&mailbox);
        let proc_bg = Arc::clone(&processed);
        let sec_bg = Arc::clone(&last_sec);
        let worker = std::thread::spawn(move || {
            let mut last_gen = 0u64;
            while let Some((g, req, _)) = mb_bg.wait_for_next(last_gen, None) {
                last_gen = g;
                proc_bg.fetch_add(1, Ordering::SeqCst);
                if let Ok(mut s) = sec_bg.lock() {
                    *s = req.timeline_sec;
                }
            }
        });

        // Pause before export starts: submitted requests must NOT wake the worker.
        mailbox.set_paused(true);
        assert!(mailbox.is_paused());
        for i in 1..=5 {
            mailbox.submit(VideoWorkerRequest {
                timeline_sec: i as f64,
                anim_override_sec: None,
                playing: false,
                scrubbing: false,
                vp_w: 960,
                vp_h: 540,
                scene_gen: 1,
                doc_update: None,
                clip_preview: None,
            });
        }
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(
            processed.load(Ordering::SeqCst),
            0,
            "paused worker must process 0 frames during export"
        );

        // Resume after export finishes: worker wakes immediately and processes the latest target.
        mailbox.set_paused(false);
        assert!(!mailbox.is_paused());
        let deadline = Instant::now() + Duration::from_secs(2);
        while processed.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(processed.load(Ordering::SeqCst), 1);
        assert!((*last_sec.lock().unwrap() - 5.0).abs() < 1e-6);

        mailbox.stop();
        let _ = worker.join();
    }

    /// Create a synthetic NV12 D3D11 texture + `AVFrame` wrapper with rich asymmetric color/luma
    /// content so zooms, 180° rotations, device frames, PiP, blur, and shaders produce unmistakable
    /// pixel signatures on both hardware D3D11 and WARP CI.
    fn make_synthetic_nv12_avframe(
        dev: &ID3D11Device,
        w: u32,
        h: u32,
        variant: u8,
    ) -> (Box<AVFrame>, ID3D11Texture2D) {
        use windows::Win32::Graphics::Direct3D11::D3D11_SUBRESOURCE_DATA;

        let (w_us, h_us) = (w as usize, h as usize);
        let y_len = w_us * h_us;
        let uv_h = h_us / 2;
        let mut data = vec![128u8; y_len + w_us * uv_h];
        for y in 0..h_us {
            for x in 0..w_us {
                let luma = if variant == 0 {
                    // Screen: 4 strongly distinct quadrants + diagonal stripe + bright bottom-right target
                    let quad = match (x >= w_us / 2, y >= h_us / 2) {
                        (false, false) => 42u8,
                        (true, false) => 120u8,
                        (false, true) => 176u8,
                        (true, true) => 228u8,
                    };
                    if (x + y) % 16 < 3 {
                        quad.saturating_sub(32).max(20)
                    } else {
                        quad
                    }
                } else {
                    // Webcam: warm radial glow over dark backdrop
                    let dx = (x as f32 / w as f32) - 0.5;
                    let dy = (y as f32 / h as f32) - 0.5;
                    let d = (dx * dx + dy * dy).sqrt();
                    if d < 0.32 { 210u8 } else { 54u8 }
                };
                data[y * w_us + x] = luma;
            }
        }
        for cy in 0..uv_h {
            for cx in 0..(w_us / 2) {
                let (u, v) = if variant == 0 {
                    match (cx >= w_us / 4, cy >= uv_h / 2) {
                        (false, false) => (195u8, 80u8),  // cool blue top-left
                        (true, false) => (90u8, 195u8),   // warm red top-right
                        (false, true) => (85u8, 90u8),    // green bottom-left
                        (true, true) => (165u8, 185u8),   // magenta bottom-right
                    }
                } else {
                    (96u8, 178u8) // warm portrait tint
                };
                let off = y_len + cy * w_us + cx * 2;
                data[off] = u;
                data[off + 1] = v;
            }
        }

        let td = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: data.as_ptr().cast(),
            SysMemPitch: w,
            SysMemSlicePitch: 0,
        };
        unsafe {
            let mut tex: Option<ID3D11Texture2D> = None;
            dev.CreateTexture2D(&td, Some(&init), Some(&mut tex))
                .expect("CreateTexture2D synthetic NV12");
            let tex = tex.expect("synthetic NV12 texture");
            let mut frame: Box<AVFrame> = Box::new(std::mem::zeroed());
            frame.data[0] = tex.as_raw() as *mut u8;
            frame.width = w as i32;
            frame.height = h as i32;
            frame.color_range = AVColorRange::AVCOL_RANGE_MPEG;
            (frame, tex)
        }
    }

    /// Read back a `DXGI_FORMAT_B8G8R8A8_UNORM` D3D11 texture into tightly-packed BGRA bytes.
    fn readback_bgra_texture(
        dev: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        src: &ID3D11Texture2D,
        w: u32,
        h: u32,
    ) -> Vec<u8> {
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_USAGE_STAGING,
        };

        let sd = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        unsafe {
            let mut staging = None;
            dev.CreateTexture2D(&sd, None, Some(&mut staging))
                .expect("CreateTexture2D staging BGRA");
            let staging = staging.expect("staging BGRA");
            ctx.CopyResource(&staging, src);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .expect("Map staging BGRA");
            let row_bytes = (w as usize) * 4;
            let mut out = vec![0u8; row_bytes * (h as usize)];
            let pitch = mapped.RowPitch as usize;
            let base = mapped.pData as *const u8;
            for y in 0..(h as usize) {
                std::ptr::copy_nonoverlapping(
                    base.add(y * pitch),
                    out.as_mut_ptr().add(y * row_bytes),
                    row_bytes,
                );
            }
            ctx.Unmap(&staging, 0);
            out
        }
    }

    /// Compare Preview BGRA (`OutputSlot` via `blit_to`) vs Export RGBA (`readback_direct`).
    fn pixel_diff_bgra_vs_rgba(preview_bgra: &[u8], export_rgba: &[u8]) -> (u8, f64) {
        assert_eq!(preview_bgra.len(), export_rgba.len());
        let mut max_diff = 0u8;
        let mut sum_diff = 0u64;
        let pixels = preview_bgra.len() / 4;
        for i in 0..pixels {
            let o = i * 4;
            let dr = preview_bgra[o + 2].abs_diff(export_rgba[o]);
            let dg = preview_bgra[o + 1].abs_diff(export_rgba[o + 1]);
            let db = preview_bgra[o].abs_diff(export_rgba[o + 2]);
            let d = dr.max(dg).max(db);
            if d > max_diff {
                max_diff = d;
            }
            sum_diff += (dr as u64) + (dg as u64) + (db as u64);
        }
        let mean = sum_diff as f64 / (pixels.max(1) as f64 * 3.0);
        (max_diff, mean)
    }

    fn write_test_cursor_sidecar(video_path: &Path) -> std::path::PathBuf {
        let sidecar = Path::new(&format!("{}.cursor.json", video_path.display())).to_path_buf();
        // Smooth cursor sweep from top-left toward bottom-right with a click at t=1.15s.
        let mut samples = Vec::new();
        for i in 0..=40 {
            let t_ms = (i as f64) * 50.0;
            let u = (i as f64 / 40.0).clamp(0.0, 1.0);
            let cx = 0.14 + 0.72 * u;
            let cy = 0.16 + 0.68 * u;
            let interaction = if i == 23 {
                Some("click")
            } else {
                Some("move")
            };
            samples.push(serde_json::json!({
                "timeMs": t_ms,
                "cx": cx,
                "cy": cy,
                "cursorType": "arrow",
                "interactionType": interaction
            }));
        }
        let payload = serde_json::json!({ "samples": samples });
        std::fs::write(&sidecar, serde_json::to_string(&payload).unwrap())
            .expect("write temp cursor sidecar");
        sidecar
    }

    /// P0-6 + P1 GPU regression:
    /// 1. When `!cursorShow`, `PreviewCursorState` keeps cursor telemetry loaded (never calling
    ///    `comp.clear_cursor()`), so Auto-Focus Zoom follows the pointer identically to Export while
    ///    hiding only the rendered cursor glyph.
    /// 2. On 180° rotated clips, `PreviewCursorState` applies `raw.turned()` + `smoothed_with_breaks`
    ///    identically to Export (`timeline_walk.rs:763,769`).
    #[test]
    fn p0_6_hidden_cursor_keeps_auto_zoom_and_180_rotation_turns_cursor_parity() {
        use openscreen_core::document::ZoomFocusMode;
        use openscreen_core::store::next_unique_id;

        let (dev, ctx, used_warp) = create_test_d3d11_device();
        let backend = if used_warp { Backend::Cpu } else { Backend::Hardware };
        let gpu = Gpu::from_existing(dev.clone(), ctx.clone(), backend).expect("Gpu::from_existing");
        let (w, h) = (320u32, 180u32);
        let (screen_frame, _screen_tex) = make_synthetic_nv12_avframe(&dev, w, h, 0);

        let tmp_dir = std::env::temp_dir().join(format!("os_win_p06_{}", next_unique_id("c")));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let fake_video = tmp_dir.join("screen.mp4");
        std::fs::write(&fake_video, b"stub").unwrap();
        let _sidecar = write_test_cursor_sidecar(&fake_video);
        let screen_str = fake_video.to_string_lossy().into_owned();

        // --- Part A: Hidden cursor (`cursorShow = false`) with Auto-Focus Zoom ---
        let mut doc = sample_bridge_doc();
        doc.assets[0].original_path = screen_str.clone();
        doc.zoom_ranges[0].depth = 3;
        doc.zoom_ranges[0].focus = ZoomFocus { cx: 0.15, cy: 0.15 };
        doc.zoom_ranges[0].focus_mode = Some(ZoomFocusMode::Auto);
        doc.legacy_editor = Some(serde_json::json!({
            "wallpaper": "#111827",
            "padding": 0,
            "borderRadius": 0,
            "shadowIntensity": 0.0,
            "motionBlurAmount": 0.0,
            "cursorShow": false,
            "cursorSmoothing": 0.3,
            "cursorTheme": "default",
            "cursorSize": 4.0
        }));

        let t_sec = 1.6_f32;
        let (prev_scene, prev_cfg, _) =
            build_preview_scene_and_cfg(&doc, w, h, 60.0).expect("build_preview_scene_and_cfg");
        let prev_clip_scene = prev_scene.for_clip_window(0, 0.0, 5.0);
        let prev_turned = prev_clip_scene.screen_turned();
        let prev_comp = Compositor::new_sized(&gpu, w, h).expect("preview comp");
        prev_comp.set_live_params(live_params_from_scene(&prev_scene));
        prev_comp.set_scene(Some(prev_clip_scene));
        let mut cursor_state = PreviewCursorState::default();
        cursor_state.sync_for_clip(&prev_comp, &screen_str, Some(&prev_scene), 0, prev_turned);
        prev_comp.set_has_webcam(false);
        prev_comp.set_timeline_time(Some(t_sec));
        prev_comp.set_programme_time(Some(t_sec));
        prev_comp.set_cursor_time(Some(t_sec));
        unsafe {
            prev_comp
                .compose_frame(&*screen_frame, &*screen_frame, t_sec * 60.0, &prev_cfg)
                .expect("preview compose");
        }
        let slot = OutputSlot::new_shared(&dev, &dev, w, h).expect("OutputSlot");
        unsafe {
            prev_comp.blit_to(&slot.worker_rtv, 0.0, 0.0, w as f32, h as f32);
        }
        let prev_bgra = readback_bgra_texture(&dev, &ctx, &slot.worker_tex, w, h);

        // Export reference compositor (`timeline_walk.rs` exact contract).
        let exp_comp = Compositor::new_sized(&gpu, w, h).expect("export comp");
        let exp_clip_scene = prev_scene.for_clip_window(0, 0.0, 5.0);
        let exp_breaks: Vec<f32> = prev_scene
            .cursor_breaks(0)
            .map(|b| b.active_set().to_vec())
            .unwrap_or_default();
        let raw_track = CursorTrack::load(&format!("{screen_str}.cursor.json"), 0.0, 86400.0)
            .expect("load cursor track");
        exp_comp.set_live_params(live_params_from_scene(&prev_scene));
        exp_comp.set_scene(Some(exp_clip_scene));
        exp_comp.set_cursor(raw_track.smoothed_with_breaks(prev_scene.cursor.smoothing, &exp_breaks));
        exp_comp.set_has_webcam(false);
        exp_comp.set_timeline_time(Some(t_sec));
        exp_comp.set_programme_time(Some(t_sec));
        exp_comp.set_cursor_time(Some(t_sec));
        unsafe {
            exp_comp
                .compose_frame(&*screen_frame, &*screen_frame, t_sec * 60.0, &prev_cfg)
                .expect("export compose");
        }
        let (_, _, exp_rgba) = unsafe { exp_comp.readback_direct() }.expect("export readback");

        let (max_d, mean_d) = pixel_diff_bgra_vs_rgba(&prev_bgra, &exp_rgba);
        assert!(
            max_d <= 1 && mean_d < 0.05,
            "P0-6 hidden-cursor auto-zoom Preview MUST match Export (max_diff={max_d}, mean={mean_d:.4})"
        );

        // Prove clearing cursor breaks auto-zoom (confirms our fix actually changed framing!).
        prev_comp.clear_cursor();
        unsafe {
            prev_comp
                .compose_frame(&*screen_frame, &*screen_frame, t_sec * 60.0, &prev_cfg)
                .expect("cleared compose");
        }
        let (_, _, broken_rgba) = unsafe { prev_comp.readback_direct() }.expect("broken readback");
        let (_, broken_mean) = pixel_diff_bgra_vs_rgba(&prev_bgra, &broken_rgba);
        assert!(
            broken_mean > 5.0,
            "hidden-cursor auto-zoom must follow cursor telemetry instead of falling back (diff vs cleared={broken_mean:.2})"
        );

        // --- Part B: 180° rotated clip cursor parity (`raw.turned()` + `smoothed_with_breaks`) ---
        doc.zoom_ranges.clear();
        doc.timeline.clips[0].rotation = Some(180);
        doc.legacy_editor = Some(serde_json::json!({
            "wallpaper": "#111827",
            "padding": 10,
            "borderRadius": 12,
            "shadowIntensity": 0.4,
            "motionBlurAmount": 0.0,
            "cursorShow": true,
            "cursorSmoothing": 0.3,
            "cursorTheme": "default",
            "cursorSize": 4.5,
            "cursorModel3d": false
        }));
        let (rot_scene, rot_cfg, _) =
            build_preview_scene_and_cfg(&doc, w, h, 60.0).expect("rot scene");
        let rot_clip_scene = rot_scene.for_clip_window(0, 0.0, 5.0);
        assert!(rot_clip_scene.screen_turned(), "180° clip must report screen_turned()");
        prev_comp.set_live_params(live_params_from_scene(&rot_scene));
        prev_comp.set_scene(Some(rot_clip_scene));
        cursor_state.sync_for_clip(&prev_comp, &screen_str, Some(&rot_scene), 0, true);
        prev_comp.set_timeline_time(Some(1.8));
        prev_comp.set_programme_time(Some(1.8));
        prev_comp.set_cursor_time(Some(1.8));
        unsafe {
            prev_comp
                .compose_frame(&*screen_frame, &*screen_frame, 108.0, &rot_cfg)
                .expect("rot preview compose");
            prev_comp.blit_to(&slot.worker_rtv, 0.0, 0.0, w as f32, h as f32);
        }
        let rot_prev_bgra = readback_bgra_texture(&dev, &ctx, &slot.worker_tex, w, h);

        let exp_rot_clip = rot_scene.for_clip_window(0, 0.0, 5.0);
        let rot_breaks: Vec<f32> = rot_scene
            .cursor_breaks(0)
            .map(|b| b.active_set().to_vec())
            .unwrap_or_default();
        exp_comp.set_live_params(live_params_from_scene(&rot_scene));
        exp_comp.set_scene(Some(exp_rot_clip));
        exp_comp.set_cursor(
            raw_track
                .turned()
                .smoothed_with_breaks(rot_scene.cursor.smoothing, &rot_breaks),
        );
        exp_comp.set_timeline_time(Some(1.8));
        exp_comp.set_programme_time(Some(1.8));
        exp_comp.set_cursor_time(Some(1.8));
        unsafe {
            exp_comp
                .compose_frame(&*screen_frame, &*screen_frame, 108.0, &rot_cfg)
                .expect("rot export compose");
        }
        let (_, _, rot_exp_rgba) = unsafe { exp_comp.readback_direct() }.expect("rot export readback");

        let (rot_max, rot_mean) = pixel_diff_bgra_vs_rgba(&rot_prev_bgra, &rot_exp_rgba);
        assert!(
            rot_max <= 1 && rot_mean < 0.05,
            "180° rotated clip cursor Preview MUST match Export (max_diff={rot_max}, mean={rot_mean:.4})"
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    /// Windows CI SSOT Pixel-Diff Gate (`Preview == Export`):
    /// Renders a kitchen-sink scene combining 3D Zoom `orbit`, 3D Cursor (`studio-ink` Mode 15/16),
    /// Motion Blur (`mblur_n = 8`), Off-Menu `shader_effects`, Device Frame (`window` dark),
    /// Webcam PiP, Text/Arrow/Blur Annotations, and Captions through `compositor_bridge` Preview
    /// (`blit_to` -> shared BGRA `OutputSlot`) vs independent Export `Compositor` (`readback_direct`)
    /// and asserts strict pixel parity.
    #[test]
    fn windows_ci_pixel_diff_kitchen_sink_preview_equals_export() {
        use openscreen_core::captions::{write_caption_settings, CaptionSettings};
        use openscreen_core::document::{
            AnnotationStyle, AnnotationType, ArrowDirection, AxcutAnnotationRegion,
            AxcutShaderEffect, AxcutShaderEffectRange, AxcutTranscript, AxcutTranscriptSegment,
            AxcutWord, BlurColor, BlurData, BlurShape, BlurType, AxcutCameraTrack, FigureData,
            FontStyleKind, FontWeightKind, Point2D, Rotation3DPreset, ShaderEffectParam,
            ShaderEffectTarget, ShaderEffectValue, Size2D, TextAlignKind, TextDecorationKind,
            TranscriptSegmentKind, ZoomFocusMode,
        };
        use openscreen_core::store::next_unique_id;

        let default_ann_style = || AnnotationStyle {
            color: "#ffffff".into(),
            background_color: "rgba(15,23,42,0.75)".into(),
            last_background_color: None,
            font_size: 28.0,
            font_family: "Inter".into(),
            font_weight: FontWeightKind::Bold,
            font_style: FontStyleKind::Normal,
            text_decoration: TextDecorationKind::None,
            text_align: TextAlignKind::Center,
            text_animation: None,
        };

        let (dev, ctx, used_warp) = create_test_d3d11_device();
        let backend = if used_warp { Backend::Cpu } else { Backend::Hardware };
        let gpu = Gpu::from_existing(dev.clone(), ctx.clone(), backend).expect("Gpu::from_existing");
        let (w, h) = (320u32, 180u32);
        let (screen_frame, _screen_tex) = make_synthetic_nv12_avframe(&dev, w, h, 0);
        let (webcam_frame, _webcam_tex) = make_synthetic_nv12_avframe(&dev, 160, 120, 1);

        let tmp_dir = std::env::temp_dir().join(format!("os_win_ks_{}", next_unique_id("k")));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let fake_screen = tmp_dir.join("screen.mp4");
        let fake_cam = tmp_dir.join("webcam.mp4");
        std::fs::write(&fake_screen, b"stub").unwrap();
        std::fs::write(&fake_cam, b"stub").unwrap();
        let _sidecar = write_test_cursor_sidecar(&fake_screen);
        let screen_str = fake_screen.to_string_lossy().into_owned();
        let cam_str = fake_cam.to_string_lossy().into_owned();

        let mut doc = sample_bridge_doc();
        doc.assets[0].original_path = screen_str.clone();
        doc.assets[0].camera_track = Some(AxcutCameraTrack {
            source_path: cam_str,
            width: Some(160),
            height: Some(120),
            ..AxcutCameraTrack::default()
        });
        // 1. 3D Zoom `orbit` + Auto-Follow
        doc.zoom_ranges[0].depth = 2;
        doc.zoom_ranges[0].focus_mode = Some(ZoomFocusMode::Auto);
        doc.zoom_ranges[0].rotation_preset = Some(Rotation3DPreset::Orbit);

        // 2. Annotations: Text + Arrow Figure + Privacy Mosaic Blur
        doc.annotations.push(AxcutAnnotationRegion {
            id: "ann_text".into(),
            start_ms: 0.0,
            end_ms: 4000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(0.0),
            source_end_sec: Some(4.0),
            kind: AnnotationType::Text,
            content: "SSOT Parity".into(),
            text_content: Some("SSOT Parity".into()),
            image_content: None,
            space: Some("frame".into()),
            position: Point2D { x: 8.0, y: 10.0 },
            size: Size2D { width: 32.0, height: 14.0 },
            style: default_ann_style(),
            z_index: 1,
            annotation_source: None,
            figure_data: None,
            blur_data: None,
        });
        doc.annotations.push(AxcutAnnotationRegion {
            id: "ann_arrow".into(),
            start_ms: 0.0,
            end_ms: 4000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(0.0),
            source_end_sec: Some(4.0),
            kind: AnnotationType::Figure,
            content: String::new(),
            text_content: None,
            image_content: None,
            space: Some("screen".into()),
            position: Point2D { x: 20.0, y: 28.0 },
            size: Size2D { width: 18.0, height: 14.0 },
            style: default_ann_style(),
            z_index: 2,
            annotation_source: None,
            figure_data: Some(FigureData {
                arrow_direction: ArrowDirection::DownRight,
                color: "#10b981".into(),
                stroke_width: 4.0,
            }),
            blur_data: None,
        });
        doc.annotations.push(AxcutAnnotationRegion {
            id: "ann_blur".into(),
            start_ms: 0.0,
            end_ms: 4000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(0.0),
            source_end_sec: Some(4.0),
            kind: AnnotationType::Blur,
            content: String::new(),
            text_content: None,
            image_content: None,
            space: Some("screen".into()),
            position: Point2D { x: 10.0, y: 55.0 },
            size: Size2D { width: 22.0, height: 18.0 },
            style: default_ann_style(),
            z_index: 3,
            annotation_source: None,
            figure_data: None,
            blur_data: Some(BlurData {
                kind: BlurType::Mosaic,
                shape: BlurShape::Rectangle,
                color: BlurColor::Black,
                intensity: 12.0,
                block_size: 16.0,
                freehand_points: None,
            }),
        });

        // 3. Captions + Transcript cue active at t = 1.2s
        doc.transcripts.push(AxcutTranscript {
            asset_id: "a1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "seg1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.5,
                end_sec: 2.5,
                text: "Preview matches export".into(),
                word_ids: vec!["w1".into(), "w2".into(), "w3".into()],
            }],
            words: vec![
                AxcutWord {
                    id: "w1".into(),
                    fragment_of: None,
                    segment_id: "seg1".into(),
                    start_sec: 0.5,
                    end_sec: 1.0,
                    text: "Preview".into(),
                    original_text: None,
                    source: None,
                    camera_requested: None,
                    keep_voice: false,
                },
                AxcutWord {
                    id: "w2".into(),
                    fragment_of: None,
                    segment_id: "seg1".into(),
                    start_sec: 1.0,
                    end_sec: 1.6,
                    text: "matches".into(),
                    original_text: None,
                    source: None,
                    camera_requested: None,
                    keep_voice: false,
                },
                AxcutWord {
                    id: "w3".into(),
                    fragment_of: None,
                    segment_id: "seg1".into(),
                    start_sec: 1.6,
                    end_sec: 2.4,
                    text: "export".into(),
                    original_text: None,
                    source: None,
                    camera_requested: None,
                    keep_voice: false,
                },
            ],
        });

        // 4. Off-Menu Shader Effect (WGSL contract 1, warm tint shift)
        const WGSL_TINT_SHIFT: &str = "fn effect(uv: vec2<f32>) -> vec4<f32> {\n    let c = frame(uv);\n    return vec4<f32>(min(c.r + params.boost, 1.0), c.g * 0.82, min(c.b + 0.12, 1.0), c.a);\n}\n";
        doc.shader_effects = Some(vec![AxcutShaderEffect {
            id: "fx_ssot".into(),
            name: "Warm Shift".into(),
            description: "Deterministic SSOT shader parity check".into(),
            contract: openscreen_compositor::shader_fx::CONTRACT,
            code: WGSL_TINT_SHIFT.into(),
            params: vec![ShaderEffectParam::Number {
                name: "boost".into(),
                label: "Boost".into(),
                default: 0.18,
                min: 0.0,
                max: 1.0,
            }],
            image: None,
            origin: RegionOrigin::Agent,
            cost: None,
        }]);
        let mut fx_vals = HashMap::new();
        fx_vals.insert("boost".into(), ShaderEffectValue::Number(0.22));
        doc.shader_effect_ranges = Some(vec![AxcutShaderEffectRange {
            id: "fxr_1".into(),
            start_ms: 500.0,
            end_ms: 2500.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(0.5),
            source_end_sec: Some(2.5),
            effect_id: "fx_ssot".into(),
            values: fx_vals,
            animate: None,
            target: ShaderEffectTarget::Image,
        }]);

        // 5. Device Frame + 3D Cursor (`studio-ink`) + Motion Blur + Webcam PiP
        doc.legacy_editor = Some(serde_json::json!({
            "wallpaper": "linear-gradient(135deg, #0f172a, #1e3a5f)",
            "padding": 35,
            "borderRadius": 20,
            "shadowIntensity": 0.65,
            "motionBlurAmount": 0.35,
            "depthOfField": true,
            "frame": "window",
            "frameTheme": "dark",
            "webcamLayoutPreset": "picture-in-picture",
            "showWebcam": true,
            "webcamAnchor": "bottom-right",
            "webcamMaskShape": "square",
            "webcamRoundness": 0.7,
            "webcamSizePreset": 30,
            "webcamShadowIntensity": 0.5,
            "cursorShow": true,
            "cursorTheme": "studio-ink",
            "cursorModel3d": true,
            "cursorSize": 4.0,
            "cursorSmoothing": 0.3,
            "cursorMotionBlur": 0.35,
            "cursorClickImpact": true
        }));
        let cap = CaptionSettings {
            enabled: true,
            ..CaptionSettings::default()
        };
        write_caption_settings(&mut doc, &cap);

        let t_sec = 1.2_f32;
        let frame_idx = t_sec * 60.0;

        // Build end-to-end through `compositor_bridge::build_preview_scene_and_cfg` (SSOT with Export!).
        let (full_scene, cfg, full_mblur_n) =
            build_preview_scene_and_cfg(&doc, w, h, 60.0).expect("build_preview_scene_and_cfg");
        assert!(!full_scene.zoom_regions.is_empty(), "3D orbit zoom present");
        assert!(full_scene.cursor.model3d, "3D cursor enabled");
        assert!(!full_scene.annotations.is_empty(), "annotations + captions present");
        assert!(
            !full_scene.shader_effects.is_empty(),
            "build_scene_description MUST emit live Off-Menu shader_effects from AxcutDocument"
        );
        assert_eq!(full_mblur_n, 8, "motion blur must enable 8-tap mblur_n");
        assert_eq!(cfg.mblur_n, 8);

        // Build Export `Scene` independently via `native_export`'s exact path.
        let mut exp_desc = build_scene_description(
            &doc,
            SceneOutput {
                width: w,
                height: h,
                fps: Some(60.0),
            },
        );
        resolve_scene_assets_for_document(&doc, &mut exp_desc);
        let exp_full_scene = Scene::from_json(&serde_json::to_string(&exp_desc).unwrap())
            .expect("export Scene::from_json");
        let mut exp_cfg = Cfg::c8();
        exp_cfg.cursor = exp_full_scene.cursor.show;
        exp_cfg.bg_blur = exp_full_scene.effects.blur;
        exp_cfg.mblur_n = if exp_full_scene.effects.motion_blur > 0.01 { 8 } else { 1 };

        // Preview Compositor (exact `compositor_bridge` pipeline: `live_params` + `PreviewCursorState`
        // + `shader_fx_landed` + `compose_frame` + `blit_to` -> shared `OutputSlot`).
        let prev_comp = Compositor::new_sized(&gpu, w, h).expect("preview comp");
        let mut lp = live_params_from_scene(&full_scene);
        lp.has_webcam = true;
        prev_comp.set_live_params(lp);
        let prev_clip = full_scene.for_clip_window(0, 0.0, 5.0);
        let prev_turned = prev_clip.screen_turned();
        prev_comp.set_scene(Some(prev_clip));
        let mut cursor_state = PreviewCursorState::default();
        cursor_state.sync_for_clip(&prev_comp, &screen_str, Some(&full_scene), 0, prev_turned);
        let _ = prev_comp.shader_fx_landed();
        prev_comp.set_has_webcam(true);
        prev_comp.set_timeline_time(Some(t_sec));
        prev_comp.set_programme_time(Some(t_sec));
        prev_comp.set_cursor_time(Some(t_sec));
        unsafe {
            prev_comp
                .compose_frame(&*screen_frame, &*webcam_frame, frame_idx, &cfg)
                .expect("preview kitchen-sink compose");
        }
        let slot = OutputSlot::new_shared(&dev, &dev, w, h).expect("OutputSlot");
        unsafe {
            prev_comp.blit_to(&slot.worker_rtv, 0.0, 0.0, w as f32, h as f32);
        }
        let prev_bgra = readback_bgra_texture(&dev, &ctx, &slot.worker_tex, w, h);

        // Independent Export Compositor (exact `native_export` + `timeline_walk` pipeline).
        let exp_comp = Compositor::new_sized(&gpu, w, h).expect("export comp");
        let mut exp_lp = live_params_from_scene(&exp_full_scene);
        exp_lp.has_webcam = true;
        exp_comp.set_live_params(exp_lp);
        let exp_clip = exp_full_scene.for_clip_window(0, 0.0, 5.0);
        exp_comp.set_scene(Some(exp_clip));
        let raw_track = CursorTrack::load(&format!("{screen_str}.cursor.json"), 0.0, 86400.0)
            .expect("load cursor sidecar");
        let breaks: Vec<f32> = exp_full_scene
            .cursor_breaks(0)
            .map(|b| b.active_set().to_vec())
            .unwrap_or_default();
        exp_comp.set_cursor(raw_track.smoothed_with_breaks(exp_full_scene.cursor.smoothing, &breaks));
        exp_comp.set_has_webcam(true);
        exp_comp.set_timeline_time(Some(t_sec));
        exp_comp.set_programme_time(Some(t_sec));
        exp_comp.set_cursor_time(Some(t_sec));
        unsafe {
            exp_comp
                .compose_frame(&*screen_frame, &*webcam_frame, frame_idx, &exp_cfg)
                .expect("export kitchen-sink compose");
        }
        let (_, _, exp_rgba) = unsafe { exp_comp.readback_direct() }.expect("export readback");

        // 1. Assert non-blank rendered image.
        let non_dark = exp_rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] > 30 || px[1] > 30 || px[2] > 30)
            .count();
        assert!(
            non_dark > (w * h) as usize / 4,
            "kitchen-sink render must produce vivid pixels (non_dark={non_dark})"
        );

        // 2. Assert strict pixel match: Windows Preview == Export!
        let (max_diff, mean_diff) = pixel_diff_bgra_vs_rgba(&prev_bgra, &exp_rgba);
        assert!(
            max_diff <= 1 && mean_diff < 0.05,
            "Windows Kitchen-Sink Preview MUST match Export pixel-for-pixel (max_diff={max_diff}, mean_diff={mean_diff:.4})"
        );

        // 3. Assert Off-Menu `shader_effects` visibly altered pixels compared to no-shader baseline!
        let mut no_fx_doc = doc.clone();
        no_fx_doc.shader_effects = None;
        no_fx_doc.shader_effect_ranges = None;
        let (no_fx_scene, no_fx_cfg, _) =
            build_preview_scene_and_cfg(&no_fx_doc, w, h, 60.0).expect("no-fx scene");
        assert!(no_fx_scene.shader_effects.is_empty());
        exp_comp.set_scene(Some(no_fx_scene.for_clip_window(0, 0.0, 5.0)));
        unsafe {
            exp_comp
                .compose_frame(&*screen_frame, &*webcam_frame, frame_idx, &no_fx_cfg)
                .expect("no-fx compose");
        }
        let (_, _, no_fx_rgba) = unsafe { exp_comp.readback_direct() }.expect("no-fx readback");
        let (_, fx_delta) = pixel_diff_bgra_vs_rgba(&prev_bgra, &no_fx_rgba);
        assert!(
            fx_delta > 8.0,
            "Off-Menu shader_effects must visibly alter composed pixels in Preview & Export (delta={fx_delta:.2})"
        );

        eprintln!(
            "[Win CI Pixel-Diff PASS] kitchen-sink Preview==Export max_diff={max_diff} mean_diff={mean_diff:.4} shader_fx_delta={fx_delta:.1}"
        );
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn synth_speech_freeze_hold_pins_screen_decode_to_zero_while_advancing_camera_and_programme() {
        use openscreen_core::document::{
            InsertedSpeechMeta, InsertedSpeechMode, InsertedWebcamMode,
        };

        let mut doc = sample_bridge_doc();
        let normal_clip = doc.timeline.clips[0].clone();
        let synth_clip = AxcutClip {
            id: "clip_synth_1".into(),
            asset_id: "a_synth".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(22.5),
            timeline_start_sec: 5.0,
            timeline_end_sec: 27.5,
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
                split_source_sec: 5.0,
                animated_webcam_path: Some("camera-25fps.mp4".into()),
            }),
            sound: None,
        };
        doc.timeline.clips.push(synth_clip.clone());

        // Normal clip advances screen decode target & bucket with source_time_sec.
        assert_eq!(preview_screen_decode_target(&normal_clip, 0.0, 60.0), (0.0, 0));
        assert_eq!(preview_screen_decode_target(&normal_clip, 3.25, 60.0), (3.25, 195));

        // Purple freeze-hold (`is_synth_speech()`) pins ONLY screen decode to (0.0, 0),
        // while camera `wt`, L1 `frame_bucket`, and `programme_t` advance cleanly.
        let cam_offset_sec = 0.5;
        let cam_fps = 25.0;
        let mut prev_prog = -1.0_f64;
        let mut prev_cam_bucket = -1_i64;
        for &src_t in &[0.6, 5.7, 15.0, 21.5] {
            assert_eq!(preview_screen_decode_target(&synth_clip, src_t, 60.0), (0.0, 0));

            let l1_frame_bucket = (src_t.max(0.0) * 60.0).round() as i64;
            assert!(l1_frame_bucket > 0, "L1 composited cache bucket must advance");

            let wt = (src_t - cam_offset_sec).max(0.0);
            let cam_bucket = (wt * cam_fps).round() as i64;
            assert!(cam_bucket > prev_cam_bucket, "camera bucket must advance");
            prev_cam_bucket = cam_bucket;

            let prog = project_doc_raw_to_programme_sec(&doc, synth_clip.timeline_start_sec + src_t);
            assert!(prog > prev_prog, "programme time must advance across freeze hold");
            prev_prog = prog;
        }

        // Fast-keyframe flags: screen stays exact/bucket-0 on static holds while camera
        // independently uses fast_keyframe on large jumps even when screen_nv12_hit is true.
        assert_eq!(
            scrub_fast_keyframe_flags(true, true, Some(false), true, false, true),
            (false, true)
        );
        assert_eq!(
            scrub_fast_keyframe_flags(true, false, Some(false), true, false, true),
            (false, true)
        );
        // Refine pass disables both fast-keyframe flags so camera sharpens to exact frame
        // while screen stays a bucket-0 hit (zero screen re-decode).
        assert_eq!(
            scrub_fast_keyframe_flags(true, true, Some(false), true, true, true),
            (false, false)
        );
        // Normal clip: screen hit does NOT block camera fast-keyframe on large jumps.
        assert_eq!(
            scrub_fast_keyframe_flags(false, true, Some(false), true, false, true),
            (false, true)
        );
        assert_eq!(
            scrub_fast_keyframe_flags(false, false, None, true, false, true),
            (true, false)
        );

        // `WebcamDecodeResp` `real_fps` propagation learns 25 fps instead of 30 fps fallback.
        let (store_bucket, learned) = webcam_store_bucket(2.0, 30.0, 25.0, false, 999);
        assert_eq!(learned, Some(25.0));
        assert_eq!(store_bucket, 50, "2.0s * 25fps = bucket 50 (not 60)");
        let (kf_bucket, learned_kf) = webcam_store_bucket(2.0, 30.0, 25.0, true, 36);
        assert_eq!(learned_kf, Some(25.0));
        assert_eq!(kf_bucket, 36, "fast_keyframe stores decoded keyframe bucket");
        let (fallback_bucket, invalid_fps) = webcam_store_bucket(2.0, 30.0, 0.0, false, 0);
        assert_eq!(invalid_fps, None);
        assert_eq!(fallback_bucket, 60);
    }

    #[test]
    fn webcam_decode_worker_propagates_real_fps_for_25fps_clip() {
        let Some(ffmpeg) = crate::settings_store::resolve_ffmpeg_executable()
            .or_else(crate::settings_store::find_ffmpeg_binary)
        else {
            return;
        };
        let Ok(gpu) = Gpu::create_backend(Backend::Hardware, false) else {
            return;
        };
        let Ok(worker) = WebcamDecodeWorker::spawn(gpu.device.clone()) else {
            return;
        };

        let tmp_dir = std::env::temp_dir().join(format!(
            "os_cam_fps_test_{}",
            openscreen_core::store::next_unique_id("w")
        ));
        std::fs::create_dir_all(&tmp_dir).expect("create temp dir");
        let cam_mp4 = tmp_dir.join("cam_25fps.mp4");
        let mut cmd = std::process::Command::new(&ffmpeg);
        let status = cmd
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x224466:s=320x180:r=25:d=1.0",
                "-pix_fmt",
                "yuv420p",
                "-g",
                "12",
                "-movflags",
                "+faststart",
            ])
            .arg(&cam_mp4)
            .status()
            .expect("spawn ffmpeg");
        assert!(status.success(), "ffmpeg failed generating 25fps test clip");

        let cam_str = cam_mp4.to_string_lossy().into_owned();
        let cam_hash = hash_str_u64(&cam_str);
        assert!(worker.dispatch(WebcamDecodeReq {
            cam_path: cam_str,
            cam_hash,
            target_sec: 0.4,
            approx_fps: 30.0, // stale fallback before stream_fps_map learns 25 fps
            playing: false,
            scrubbing: true,
            fast_keyframe: false,
            is_backward: false,
        }));
        let resp = worker.finish(&gpu.context).expect("webcam decode response");
        assert!(
            (resp.real_fps - 25.0).abs() < 0.1,
            "expected WebcamDecodeResp.real_fps == 25.0, got {}",
            resp.real_fps
        );
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
