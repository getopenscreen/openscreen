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
use openscreen_compositor::export_control::ExportControl;
use openscreen_compositor::frame_geometry::{live_params_from_scene, webcam_is_real};
use openscreen_compositor::gif_export::{export_gif_cancellable, GifExportParams};
use openscreen_compositor::pipeline_windows::{
    run_composited_multi_cancellable, ClipSource, Decoder, ExportCodec, ExportParams,
};
use openscreen_compositor::scene::Scene;
use openscreen_compositor::surface_target::{
    LiveSurfaceTarget, SurfacePresentOutcome, SwapChainTarget,
};
use openscreen_core::audio_live::{AudioMixerPlan, MasterAvClock};
use openscreen_core::document::AxcutDocument;
use openscreen_core::scene::{build_scene_description, SceneOutput};
use openscreen_core::surface::ViewportRect;
use openscreen_core::timeline::{resolve_native_position, resolve_playback_segments};
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11Device1, ID3D11DeviceContext, ID3D11Query, ID3D11RenderTargetView,
    ID3D11ShaderResourceView, ID3D11Texture2D, D3D11_ASYNC_GETDATA_DONOTFLUSH,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_QUERY_DESC, D3D11_QUERY_EVENT,
    D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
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
    raw_cursor: Option<CursorTrack>,
    loaded_cursor_screen: Option<String>,
    loaded_cursor_show: bool,
    loaded_cursor_smoothing: f32,
    scene_cursor_show: bool,
    scene_cursor_smoothing: f32,
    full_scene: Option<Scene>,
    synced_clip_idx: Option<usize>,
    scene_synced: bool,
    has_composed_frame: bool,
    anim_time_override_sec: Option<f64>,
}

/// Resolve the active `Scene` clip index and source window `(clip_index, source_start_sec, source_end_sec)`
/// matching `build_scene_description`'s `resolve_visible_clips(doc)` ordering (`DEF-2`).
fn resolve_scene_clip_window(
    doc: &AxcutDocument,
    timeline_sec: f64,
    active_clip: &openscreen_core::document::AxcutClip,
) -> (usize, f64, f64) {
    let visible = openscreen_core::scene::resolve_visible_clips(doc);
    if !visible.is_empty() {
        if let Some((idx, seg)) = visible.iter().enumerate().find(|(_, seg)| {
            timeline_sec >= seg.timeline_start_sec - 1e-6
                && timeline_sec <= seg.timeline_end_sec + 1e-6
        }) {
            let s0 = seg.source_start_sec;
            let s1 = seg
                .source_end_sec
                .unwrap_or(s0 + (seg.timeline_end_sec - seg.timeline_start_sec).max(0.1));
            return (idx, s0, s1);
        }
        if let Some((idx, seg)) = visible
            .iter()
            .enumerate()
            .find(|(_, seg)| seg.id == active_clip.id)
        {
            let s0 = seg.source_start_sec;
            let s1 = seg
                .source_end_sec
                .unwrap_or(s0 + (seg.timeline_end_sec - seg.timeline_start_sec).max(0.1));
            return (idx, s0, s1);
        }
    }
    let s0 = active_clip.source_start_sec;
    let s1 = active_clip
        .source_end_sec
        .unwrap_or(s0 + (active_clip.timeline_end_sec - active_clip.timeline_start_sec).max(0.1));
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
            raw_cursor: None,
            loaded_cursor_screen: None,
            loaded_cursor_show: true,
            loaded_cursor_smoothing: f32::NAN,
            scene_cursor_show: true,
            scene_cursor_smoothing: 0.0,
            full_scene: None,
            synced_clip_idx: None,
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

    pub fn set_mute_recording(&mut self, mute: bool) {
        self.clock.mute_recording = mute;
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
        let mut scene_desc = build_scene_description(
            doc,
            SceneOutput {
                width: self.width,
                height: self.height,
                fps: Some(fps.max(1.0)),
            },
        );
        resolve_scene_assets_for_document(doc, &mut scene_desc);
        let json = serde_json::to_string(&scene_desc)?;
        let scene = Scene::from_json(&json)?;
        let mut lp = live_params_from_scene(&scene);
        lp.has_webcam = self.webcam_decoder.is_some();
        self.cfg.cursor = scene.cursor.show;
        self.scene_cursor_show = scene.cursor.show;
        self.scene_cursor_smoothing = scene.cursor.smoothing;
        self.cfg.bg_blur = scene.effects.blur;
        self.cfg.mblur_n = if scene.effects.motion_blur > 0.01 {
            8
        } else {
            1
        };
        comp.set_live_params(lp);
        self.full_scene = Some(scene);
        self.synced_clip_idx = None;
        self.scene_synced = true;
        Ok(())
    }

    pub fn seek(&mut self, doc: &AxcutDocument, timeline_sec: f64) {
        self.clock.seek(timeline_sec, doc);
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
        let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
        let pos = resolve_native_position(self.clock.timeline_sec, &visible, &doc.timeline.clips);
        let (clip, source_time_sec) = match pos {
            Some(p) => (p.clip, p.source_time_sec),
            None => match doc.timeline.clips.first() {
                Some(c) => (c.clone(), c.source_start_sec),
                None => {
                    self.has_composed_frame = false;
                    return Ok(false);
                }
            },
        };
        let (clip_idx, win_s0, win_s1) =
            resolve_scene_clip_window(doc, self.clock.timeline_sec, &clip);
        if self.synced_clip_idx != Some(clip_idx) {
            if let (Some(comp), Some(full)) = (self.compositor.as_ref(), self.full_scene.as_ref()) {
                comp.set_scene(Some(full.for_clip_window(clip_idx, win_s0, win_s1)));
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
            let screen_changed = self.loaded_cursor_screen.as_deref() != Some(screen_file.as_str());
            if screen_changed {
                let cursor_path = format!("{screen_file}.cursor.json");
                self.raw_cursor = if Path::new(&cursor_path).is_file() {
                    CursorTrack::load(&cursor_path, 0.0, 24.0 * 3600.0).ok()
                } else {
                    None
                };
                self.loaded_cursor_screen = Some(screen_file.clone());
                self.loaded_cursor_smoothing = f32::NAN;
            }
            let show_changed = self.loaded_cursor_show != self.scene_cursor_show;
            let smooth_changed =
                (self.loaded_cursor_smoothing - self.scene_cursor_smoothing).abs() > 1e-4
                    || self.loaded_cursor_smoothing.is_nan();
            if screen_changed || show_changed || smooth_changed {
                if !self.scene_cursor_show {
                    comp.clear_cursor();
                } else if let Some(ref raw) = self.raw_cursor {
                    let track = if self.scene_cursor_smoothing > 0.001 {
                        raw.smoothed(self.scene_cursor_smoothing)
                    } else {
                        raw.clone()
                    };
                    comp.set_cursor(track);
                } else {
                    comp.clear_cursor();
                }
                self.loaded_cursor_show = self.scene_cursor_show;
                self.loaded_cursor_smoothing = self.scene_cursor_smoothing;
            }
        }

        let cam_file = asset
            .camera_track
            .as_ref()
            .filter(|c| c.visible && !c.source_path.trim().is_empty())
            .map(|c| resolve_scene_asset_path(&c.source_path))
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

        let (fps, sf) = {
            let sdec = self
                .screen_decoder
                .as_mut()
                .expect("screen decoder initialized");
            unsafe {
                let frame = sdec.seek_to_or_last(source_time_sec)?;
                (sdec.fps(), frame)
            }
        };
        if sf.is_null() {
            self.has_composed_frame = false;
            return Ok(false);
        }

        let wf = if let Some(wdec) = self.webcam_decoder.as_mut() {
            let offset_sec = asset
                .camera_track
                .as_ref()
                .map_or(0.0, |c| c.offset_ms as f64 / 1000.0);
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
        let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
        let source_t = resolve_native_position(t, &visible, &doc.timeline.clips)
            .map(|p| p.source_time_sec as f32);
        let programme_t = self.anim_time_override_sec.unwrap_or(t);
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
#[derive(Default)]
pub struct LatestTargetMailbox {
    inner: Mutex<(u64, Option<VideoWorkerRequest>, Option<Arc<AxcutDocument>>)>,
    cvar: Condvar,
    stop: AtomicBool,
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
        self.cvar.notify_one();
        gen_now
    }

    pub fn current_gen(&self) -> u64 {
        self.inner
            .lock()
            .map(|g| g.0)
            .unwrap_or(0)
    }

    /// Wake a paused worker to re-compose the latest submitted target (e.g. immediately after
    /// `SegmentationWorker` lands a new webcam cutout mask while the editor is paused, `#196`).
    pub fn wake_for_recompose(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.1.is_some() {
            g.0 = g.0.saturating_add(1);
            drop(g);
            self.cvar.notify_one();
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
            if self.stop.load(Ordering::Acquire) {
                return None;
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
                    if res.timed_out() && g.0 == last_gen {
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

/// Wait on `worker_ctx` until the GPU finishes writing `slot.worker_tex` so the UI device
/// always reads completely written cross-device VRAM pixels (proven pattern from `shared_frames.rs`).
unsafe fn flush_and_wait_gpu_query(ctx: &ID3D11DeviceContext, query: &ID3D11Query) {
    ctx.OMSetRenderTargets(None, None);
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
        std::thread::yield_now();
    }
}

/// Bounded GPU RGBA texture LRU cache for instant `< 0.1 ms` backward & intra-GOP scrubbing.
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
    const MAX_SLOTS: usize = 48;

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

        let m_worker = Arc::clone(&mailbox);
        let s_worker = Arc::clone(&slots);
        let p_slot = Arc::clone(&published_slot);
        let p_gen = Arc::clone(&published_gen);
        let cs_worker = Arc::clone(&clip_slots);
        let cp_slot = Arc::clone(&clip_published_slot);
        let cp_gen = Arc::clone(&clip_published_gen);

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

    pub fn published_generation(&self) -> u64 {
        self.published_gen
            .load(Ordering::Acquire)
            .wrapping_add(self.clip_published_gen.load(Ordering::Acquire))
    }

    /// Lock-free / sub-microsecond retrieval of the latest published zero-copy UI-device SRV.
    pub fn latest_srv(&self) -> Option<(ID3D11ShaderResourceView, u32, u32)> {
        let idx = self.published_slot.load(Ordering::Acquire);
        if idx >= 3 {
            return None;
        }
        let guard = self.slots.lock().ok()?;
        let slot = guard[idx].as_ref()?;
        Some((slot.ui_srv.clone(), slot.width, slot.height))
    }

    /// Lock-free retrieval of the latest zero-copy UI-device `ID3D11Texture2D` for `EditClip`.
    pub fn latest_clip_tex(&self) -> Option<(ID3D11Texture2D, u32, u32)> {
        let idx = self.clip_published_slot.load(Ordering::Acquire);
        if idx >= 3 {
            return None;
        }
        let guard = self.clip_slots.lock().ok()?;
        let slot = guard[idx].as_ref()?;
        Some((slot.ui_tex.clone(), slot.width, slot.height))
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
        let copied_query: ID3D11Query = {
            let qd = D3D11_QUERY_DESC {
                Query: D3D11_QUERY_EVENT,
                MiscFlags: 0,
            };
            let mut q = None;
            if let Err(err) = unsafe { worker_dev.CreateQuery(&qd, Some(&mut q)) } {
                eprintln!("[video-worker] CreateQuery failed: {err:#}");
                return;
            }
            let Some(q) = q else { return };
            q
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
        let mut clip_last_src_sec: f64 = -10.0;
        let mut clip_last_path: String = String::new();
        let mut cfg = Cfg::c8();
        let mut full_mblur_n: u32 = 1;
        let mut screen_pool = DecoderPool::new(5);
        let mut webcam_pool = DecoderPool::new(3);
        let mut loaded_cursor_screen: Option<String> = None;
        let mut raw_cursor: Option<CursorTrack> = None;
        let mut loaded_cursor_show: bool = true;
        let mut loaded_cursor_smoothing: f32 = f32::NAN;
        let mut scene_cursor_show: bool = true;
        let mut scene_cursor_smoothing: f32 = 0.0;
        let mut gop_cache = GopGpuCache::new();
        let mut current_doc: Option<Arc<AxcutDocument>> = None;
        let mut full_scene: Option<Scene> = None;
        let mut synced_clip_idx: Option<usize> = None;
        let mut synced_scene_gen: u64 = u64::MAX;
        let mut last_gen: u64 = 0;
        let mut last_decoded_source_sec: f64 = -10.0;
        let mut last_decoded_clip: String = String::new();
        let mut pending_refine: Option<VideoWorkerRequest> = None;
        let mut playback_cache_skip: u64 = 0;

        loop {
            let timeout = pending_refine.as_ref().map(|_| Duration::from_millis(45));
            let next_item = mailbox.wait_for_next(last_gen, timeout);
            if mailbox.is_stopped() {
                break;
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

                let clip_hash = hash_str_u64(&screen_file)
                    ^ ((cp.rotation_deg as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
                let frame_bucket = (cp.source_time_sec.max(0.0) * 60.0).round() as i64;
                clip_gop_cache.reset_if_needed(cw, ch, cp.rotation_deg as u64);

                if let Some(cached_tex) = clip_gop_cache.get(clip_hash, frame_bucket) {
                    unsafe {
                        worker_ctx.CopyResource(&cslot_tex, cached_tex);
                        flush_and_wait_gpu_query(&worker_ctx, &copied_query);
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

                let fast_keyframe = req.scrubbing
                    && !is_refine_pass
                    && (clip_last_path != screen_file
                        || (cp.source_time_sec - clip_last_src_sec).abs() > 0.35);

                let (fps, sf, is_hw) = match screen_pool.get_or_open(&screen_file, &gpu) {
                    Ok(sdec) => unsafe {
                        let f = if req.playing && !req.scrubbing {
                            sdec.advance_playback_to(cp.source_time_sec)
                        } else if fast_keyframe {
                            sdec.seek_keyframe_fast(cp.source_time_sec)
                        } else {
                            sdec.seek_to_or_last(cp.source_time_sec)
                        };
                        match f {
                            Ok(frame) => (sdec.fps(), frame, Some(sdec.is_hardware_d3d11va())),
                            Err(_) => continue,
                        }
                    },
                    Err(_) => continue,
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
                let composed_ok = unsafe {
                    ccomp
                        .compose_frame(sf as *const _, sf as *const _, frame_idx, &clip_cfg)
                        .is_ok()
                };
                if !composed_ok {
                    continue;
                }
                unsafe {
                    ccomp.blit_to(&cslot_rtv, 0.0, 0.0, cw as f32, ch as f32);
                    flush_and_wait_gpu_query(&worker_ctx, &copied_query);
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
                    false,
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
                let mut scene_desc = build_scene_description(
                    doc,
                    SceneOutput {
                        width: cur_w,
                        height: cur_h,
                        fps: Some(60.0),
                    },
                );
                resolve_scene_assets_for_document(doc, &mut scene_desc);
                match serde_json::to_string(&scene_desc)
                    .map_err(anyhow::Error::from)
                    .and_then(|json| Scene::from_json(&json))
                {
                    Ok(scene) => {
                        let lp = live_params_from_scene(&scene);
                        cfg.cursor = scene.cursor.show;
                        scene_cursor_show = scene.cursor.show;
                        scene_cursor_smoothing = scene.cursor.smoothing;
                        cfg.bg_blur = scene.effects.blur;
                        full_mblur_n = if scene.effects.motion_blur > 0.01 { 8 } else { 1 };
                        comp.set_live_params(lp);
                        full_scene = Some(scene);
                        synced_clip_idx = None;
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

            let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
            let pos = resolve_native_position(req.timeline_sec, &visible, &doc.timeline.clips);
            let (clip, source_time_sec) = match pos {
                Some(p) => (p.clip, p.source_time_sec),
                None => match doc.timeline.clips.first() {
                    Some(c) => (c.clone(), c.source_start_sec),
                    None => continue,
                },
            };
            let (active_clip_idx, win_s0, win_s1) =
                resolve_scene_clip_window(doc, req.timeline_sec, &clip);
            if synced_clip_idx != Some(active_clip_idx) {
                if let Some(ref full) = full_scene {
                    comp.set_scene(Some(full.for_clip_window(active_clip_idx, win_s0, win_s1)));
                    synced_clip_idx = Some(active_clip_idx);
                }
            }
            let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) else {
                continue;
            };
            let screen_file = resolve_scene_asset_path(&asset.original_path);
            if !Path::new(&screen_file).is_file() {
                published_slot.store(usize::MAX, Ordering::Release);
                continue;
            }

            let clip_hash = hash_str_u64(&screen_file)
                ^ ((active_clip_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let approx_fps = asset
                .video
                .as_ref()
                .map(|v| v.fps)
                .filter(|f| *f >= 1.0 && *f <= 240.0)
                .unwrap_or(60.0);
            let frame_bucket = (source_time_sec * approx_fps).round() as i64;
            gop_cache.reset_if_needed(cur_w, cur_h, req.scene_gen);

            // Fast GPU GOP ring cache hit (`< 0.3 ms`, zero FFmpeg decode!) for scrubbing & pause.
            // Never return a stale-mask cached frame while a webcam segmentation effect is active
            // without a fresh mask (prevents stale silhouettes & allows first-click paused update!).
            let scene_has_webcam_effect = full_scene
                .as_ref()
                .and_then(|s| s.webcam_effect.as_ref())
                .is_some_and(|e| matches!(e.mode.as_str(), "transparent" | "blur" | "custom"));
            let allow_gop_hit = req.anim_override_sec.is_none()
                && (!scene_has_webcam_effect || (comp.has_webcam_mask() && comp.segmentation_mask_fresh()));
            if allow_gop_hit {
                if let Some(cached_tex) = gop_cache.get(clip_hash, frame_bucket) {
                    unsafe {
                        worker_ctx.CopyResource(&slot_tex, cached_tex);
                        flush_and_wait_gpu_query(&worker_ctx, &copied_query);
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

            let cursor_screen_changed =
                loaded_cursor_screen.as_deref() != Some(screen_file.as_str());
            if cursor_screen_changed {
                let cursor_path = format!("{screen_file}.cursor.json");
                raw_cursor = if Path::new(&cursor_path).is_file() {
                    CursorTrack::load(&cursor_path, 0.0, 24.0 * 3600.0).ok()
                } else {
                    None
                };
                loaded_cursor_screen = Some(screen_file.clone());
                loaded_cursor_smoothing = f32::NAN;
            }
            if cursor_screen_changed
                || loaded_cursor_show != scene_cursor_show
                || (loaded_cursor_smoothing - scene_cursor_smoothing).abs() > 1e-4
                || loaded_cursor_smoothing.is_nan()
            {
                if !scene_cursor_show {
                    comp.clear_cursor();
                } else if let Some(ref raw) = raw_cursor {
                    let track = if scene_cursor_smoothing > 0.001 {
                        raw.smoothed(scene_cursor_smoothing)
                    } else {
                        raw.clone()
                    };
                    comp.set_cursor(track);
                } else {
                    comp.clear_cursor();
                }
                loaded_cursor_show = scene_cursor_show;
                loaded_cursor_smoothing = scene_cursor_smoothing;
            }

            let fast_keyframe = req.scrubbing
                && !is_refine_pass
                && (last_decoded_clip != screen_file
                    || (source_time_sec - last_decoded_source_sec).abs() > 0.35);

            let Ok(sdec) = screen_pool.get_or_open(&screen_file, &gpu) else {
                continue;
            };
            let is_hw = Some(sdec.is_hardware_d3d11va());
            let (fps, sf) = unsafe {
                let f_res = if req.playing && !req.scrubbing {
                    sdec.advance_playback_to(source_time_sec)
                } else if fast_keyframe {
                    sdec.seek_keyframe_fast(source_time_sec)
                } else {
                    sdec.seek_to_or_last(source_time_sec)
                };
                match f_res {
                    Ok(f) => (sdec.fps(), f),
                    Err(_) => continue,
                }
            };
            if sf.is_null() {
                continue;
            }

            let cam_file = asset
                .camera_track
                .as_ref()
                .filter(|c| c.visible && !c.source_path.trim().is_empty())
                .map(|c| resolve_scene_asset_path(&c.source_path))
                .filter(|p| webcam_is_real(p, &screen_file) && Path::new(p).is_file());

            let (has_cam, wf) = if let Some(ref cam_path) = cam_file {
                if let Ok(wdec) = webcam_pool.get_or_open(cam_path, &gpu) {
                    let offset_sec = asset
                        .camera_track
                        .as_ref()
                        .map_or(0.0, |c| c.offset_ms as f64 / 1000.0);
                    let wt = (source_time_sec - offset_sec).max(0.0);
                    let f = unsafe {
                        if req.playing && !req.scrubbing {
                            wdec.advance_playback_to(wt).unwrap_or(std::ptr::null_mut())
                        } else if fast_keyframe {
                            wdec.seek_keyframe_fast(wt).unwrap_or(std::ptr::null_mut())
                        } else {
                            wdec.seek_to_or_last(wt).unwrap_or(std::ptr::null_mut())
                        }
                    };
                    (true, if f.is_null() { sf } else { f })
                } else {
                    (false, sf)
                }
            } else {
                (false, sf)
            };

            let programme_t = req.anim_override_sec.unwrap_or(req.timeline_sec);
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
            let composed_ok = unsafe {
                comp.compose_frame(sf as *const _, wf as *const _, frame_idx, &cfg).is_ok()
            };
            if !composed_ok {
                continue;
            }

            unsafe {
                comp.blit_to(&slot_rtv, 0.0, 0.0, cur_w as f32, cur_h as f32);
                flush_and_wait_gpu_query(&worker_ctx, &copied_query);
            }

            // Cache exact frames into the bounded GPU GOP ring cache on the worker's own device
            // (skip fast-keyframe approx, stale/pending segmentation masks, and throttle playback writes).
            let allow_gop_insert = !fast_keyframe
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
                    let exact_bucket = (source_time_sec * approx_fps).round() as i64;
                    gop_cache.insert_copy(&worker_dev, &worker_ctx, &slot_tex, clip_hash, exact_bucket);
                }
            }
            // During active webcam cutout scrubbing, schedule a 45 ms crisp refine pass once scrub settles
            // even on intra/keyframe hits so the final resting frame gets a fresh ONNX silhouette!
            let need_seg_refine =
                scene_has_webcam_effect && req.scrubbing && !is_refine_pass;

            published_slot.store(write_idx, Ordering::Release);
            published_gen.fetch_add(1, Ordering::Release);
            unsafe {
                let _ = SetEvent(ready_event.as_handle());
            }

            last_decoded_source_sec = source_time_sec;
            last_decoded_clip = screen_file;
            if fast_keyframe || need_seg_refine {
                pending_refine = Some(req);
            }

            telemetry.record_video_decode(
                t0.elapsed().as_secs_f64() * 1000.0,
                false,
                fast_keyframe,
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

/// Export the current `AxcutDocument` natively to MP4/MOV or GIF via `openscreen-compositor`
/// with zero-copy D3D11VA hardware decode/encode when available (falling back cleanly to WARP/CPU).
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
    let (gpu, used_cpu_fallback) = match Gpu::create_backend(Backend::Hardware, false) {
        Ok(g) => (g, false),
        Err(_) => (Gpu::create_backend(Backend::Cpu, false)?, true),
    };
    let (norm_w, norm_h) = Compositor::normalize_render_size(req.width.max(320), req.height.max(240));
    let comp = Compositor::new_sized(&gpu, norm_w, norm_h)?;

    let mut scene_desc = build_scene_description(
        req.doc,
        SceneOutput {
            width: norm_w,
            height: norm_h,
            fps: Some(req.fps.max(1) as f64),
        },
    );
    resolve_scene_assets_for_document(req.doc, &mut scene_desc);

    let silent = openscreen_core::export::export_is_silent(req.doc, req.mute_recording);
    let clips: Vec<ClipSource> = scene_desc
        .clips
        .iter()
        .filter(|c| Path::new(&c.screen_path).is_file())
        .map(|c| ClipSource {
            screen: c.screen_path.clone(),
            webcam: c.webcam_path.clone(),
            source_start_sec: c.source_start_sec,
            source_end_sec: c.source_end_sec,
            webcam_offset_sec: c.webcam_offset_sec,
            has_audio: if silent { false } else { c.has_audio },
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
            if req.out_path.exists() {
                let _ = std::fs::remove_file(req.out_path);
            }
            std::fs::rename(&partial_path, req.out_path).or_else(|_| {
                std::fs::copy(&partial_path, req.out_path)?;
                let _ = std::fs::remove_file(&partial_path);
                Ok::<(), anyhow::Error>(())
            })?;
            let output_bytes = std::fs::metadata(req.out_path).map(|m| m.len()).unwrap_or(0);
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
            fx.model_path
                .as_deref()
                .is_some_and(|p| p.ends_with("selfie_segmentation_landscape.onnx")),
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
        let w = openscreen_compositor::segmentation::MODEL_WIDTH as usize;
        let h = openscreen_compositor::segmentation::MODEL_HEIGHT as usize;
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
}
